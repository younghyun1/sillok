//! Lock down the positional transfer schema separately from the signed JSON format.
use crate::{
    Error, OBJECT_LIMIT, PAGE_COUNT, Result,
    box_key::Ciphertext,
    checkpoint::Checkpoint,
    codec::Codec,
    download::Download,
    envelope::{Envelope, Header, Suite},
    protocol::{Batch, Cursor},
    transfer::{Delivered, Delivery, Range, Upload},
};
use sillok_core::policy::{Class, Scope};
use uuid::Uuid;

/// Small synthetic signatures exercise the codec only. End-to-end tests use real keys.
fn sample() -> Result<Upload> {
    let scope = Scope {
        archive: Uuid::from_bytes([1; 16]),
        stream: Uuid::from_bytes([2; 16]),
        epoch: 3,
    };
    let signer = Uuid::from_bytes([4; 16]);
    let proof = match serde_json::from_str(r#"{"ed":"CA","pq":"CQo"}"#) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(Upload {
        batch: Batch {
            generation: Uuid::from_bytes([7; 16]),
            changes: vec![Envelope {
                header: Header {
                    version: 2,
                    suite: Suite::XChaCha20Poly1305Ed25519,
                    scope,
                    device: signer,
                    operation: Uuid::from_bytes([5; 16]),
                    class: Class::Edit,
                },
                sealed: Ciphertext {
                    nonce: [6; 24],
                    data: vec![251, 255],
                },
                signature: vec![13],
            }],
        },
        checkpoint: Checkpoint {
            scope,
            signer,
            digests: vec![[11; 32]],
            proof,
        },
    })
}

#[test]
fn transfer_v1_golden_upload_and_page() -> Result<()> {
    let mut request = match sample() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let binary = Codec::BinaryV1;
    let mut expected = vec![16];
    expected.extend([7; 16]);
    expected.extend([1, 2, 0, 16]);
    expected.extend([1; 16]);
    expected.push(16);
    expected.extend([2; 16]);
    expected.extend([6, 16]);
    expected.extend([4; 16]);
    expected.push(16);
    expected.extend([5; 16]);
    expected.push(1);
    expected.extend([6; 24]);
    expected.extend([2, 251, 255, 1, 13]);
    let checkpoint = expected.len();
    expected.push(16);
    expected.extend([1; 16]);
    expected.push(16);
    expected.extend([2; 16]);
    expected.extend([6, 16]);
    expected.extend([4; 16]);
    expected.push(1);
    expected.extend([11; 32]);
    expected.extend([1, 8, 2, 9, 10]);

    let raw = match binary.upload(&request) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(raw, expected);
    let decoded = match binary.read_upload(&raw) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(decoded.batch.changes, request.batch.changes);
    assert_eq!(decoded.checkpoint, request.checkpoint);
    let json = match serde_json::to_string(&decoded) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(json.contains(r#""data":"-_8"},"signature":"DQ""#));
    assert!(json.contains(r#""proof":{"ed":"CA","pq":"CQo"}"#));
    assert!(Codec::Json.read_upload(&raw).is_err());
    assert!(binary.read_upload(json.as_bytes()).is_err());
    assert!(binary.read_upload(&raw[..raw.len() - 1]).is_err());
    expected.push(0);
    assert!(binary.read_upload(&expected).is_err());

    let object = match request.batch.changes.pop() {
        Some(value) => value,
        None => return Err(Error::Invalid),
    };
    let after = Cursor {
        generation: request.batch.generation,
        position: 9,
    };
    let page = Delivery {
        after,
        head: 10,
        entries: vec![Delivered {
            position: 10,
            proof: 0,
            object,
        }],
        proofs: vec![request.checkpoint],
    };
    let mut response = raw[..17].to_vec();
    response.extend([18, 20, 1, 20, 0]);
    response.extend_from_slice(&raw[18..checkpoint]);
    response.push(1);
    response.extend_from_slice(&raw[checkpoint..]);
    let actual = match binary.delivery(&page) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(actual, response);
    let range = Range {
        generation: after.generation,
        after: 9,
        through: Some(10),
    };
    // Schema-valid input with unrelated digests must still fail coverage.
    assert!(matches!(
        Download::decode_as(&actual, range, binary),
        Err(Error::Authentication)
    ));
    Ok(())
}

#[test]
fn limits_apply_before_allocating_untrusted_arrays() -> Result<()> {
    let mut request = match sample() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    request.checkpoint.digests.resize(PAGE_COUNT + 1, [0; 32]);
    for codec in [Codec::BinaryV1, Codec::Json] {
        let raw = match codec.upload(&request) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(codec.read_upload(&raw).is_err());
        assert!(matches!(
            codec.read_upload(&vec![0; OBJECT_LIMIT + 1]),
            Err(Error::Limit)
        ));
    }
    let mut raw = vec![16];
    raw.extend([1; 16]);
    raw.extend([0xff; 9]);
    raw.push(1);
    assert!(Codec::BinaryV1.read_upload(&raw).is_err());
    Ok(())
}

/// Verify the reuse of hash input lengths for both sides of the last comma.
#[test]
fn measured_json_matches_the_original_serializer() -> Result<()> {
    let mut request = match sample() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let signer = match crate::device::Device::generate(request.checkpoint.signer) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut changes = std::mem::take(&mut request.batch.changes);
    for count in [1, 2, PAGE_COUNT] {
        while changes.len() < count {
            let mut next = match sample() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            changes.append(&mut next.batch.changes);
        }
        let (proof, size) = match Checkpoint::measure(&signer, request.checkpoint.scope, &changes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        request.checkpoint = proof;
        let estimated = match request.with_objects(size, changes.len()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        request.batch.changes = changes;
        let actual = match serde_json::to_vec(&request) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert_eq!(estimated, actual.len());
        changes = std::mem::take(&mut request.batch.changes);
    }
    Ok(())
}
