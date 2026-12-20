//! Interoperability with independent command-line implementations using disposable synthetic keys.
use crate::{
    box_key::Key,
    device::Device,
    grant::{Grant, Invitation},
};
use aws_lc_rs::{
    encoding::{AsDer, PublicKeyX509Der},
    signature::{ED25519, ML_DSA_87, ParsedPublicKey, VerificationAlgorithm},
};
use data_encoding::BASE64URL_NOPAD;
use sillok_core::policy::{History, Role, Scope};
use std::{fs, process::Command};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

type Error = Box<dyn std::error::Error>;
type Result<T> = std::result::Result<T, Error>;

/// Test keys never leave the ephemeral directory. A grant must carry exactly the current key.
#[test]
#[ignore = "requires Go age with native post-quantum recipient support"]
fn hybrid_grants_interoperate_with_go_age() -> Result<()> {
    let directory = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let base = directory.path();
    let owner = match Device::generate(Uuid::now_v7()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let member = match Device::generate(Uuid::now_v7()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let identity = member.identity();
    let fingerprint = match identity.fingerprint() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let previous = Scope {
        archive: Uuid::now_v7(),
        stream: Uuid::now_v7(),
        epoch: 1,
    };
    let inv = Invitation {
        id: Uuid::now_v7(),
        account: Uuid::now_v7(),
        device: member.id,
        fingerprint,
        owner: owner.id,
        role: Role::Participant,
        history: History::Current,
        previous,
        next: Scope {
            epoch: 2,
            ..previous
        },
        expires: jiff::Timestamp::MAX,
        previous_head: [2; 32],
    };
    let key = match Key::random() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let grant = match Grant::create(inv, &owner, &identity, &key, &[]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match fs::write(base.join("sealed.age"), grant.packet) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match member.persist(|_, _, secret| fs::write(base.join("identity"), secret)) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let mut output = match Command::new("age")
        .current_dir(base)
        .args(["--decrypt", "-i", "identity", "sealed.age"])
        .output()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let valid = output.status.success() && output.stdout == key.expose().as_slice();
    output.stdout.zeroize();
    assert!(
        valid,
        "the reference age reader did not accept the hybrid grant"
    );
    match fs::write(base.join("synthetic"), key.expose()) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let output = match Command::new("age")
        .current_dir(base)
        .args(["--encrypt", "--recipient", &identity.recipient, "synthetic"])
        .output()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(
        output.status.success(),
        "the reference age writer declined the recipient"
    );
    let opened = match member.receive(&output.stdout) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(opened.as_slice() == key.expose().as_slice());
    Ok(())
}

/// Use the provider's DER encoder and verify both proof signatures outside the Rust verification path.
#[test]
#[ignore = "requires OpenSSL 3.5 or newer with ML-DSA support"]
fn public_checkpoints_verify_with_openssl() -> Result<()> {
    let directory = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let base = directory.path();
    let signer = match Device::generate(Uuid::now_v7()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let identity = signer.identity();
    let body = ("synthetic", identity.device, 7_u32);
    let proof = match signer.attest("interop", &body) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let proof = match serde_json::to_value(proof) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let input = match serde_json::to_vec(&("sillok-v2-ed25519-ml-dsa-87", "interop", body)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match fs::write(base.join("message"), input) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let cases: [(&str, &'static dyn VerificationAlgorithm, &[u8]); 2] = [
        ("ed", &ED25519, &identity.verify),
        ("pq", &ML_DSA_87, &identity.durable),
    ];
    for (tag, algorithm, raw) in cases {
        let Some(sig) = proof.get(tag).and_then(serde_json::Value::as_str) else {
            return Err("missing proof".into());
        };
        let bytes = match BASE64URL_NOPAD.decode(sig.as_bytes()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match fs::write(base.join("signature"), Zeroizing::new(bytes).as_slice()) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let parsed = match ParsedPublicKey::new(algorithm, raw) {
            Ok(v) => v,
            Err(_) => return Err("invalid raw public key".into()),
        };
        let der: PublicKeyX509Der<'static> = match parsed.as_der() {
            Ok(v) => v,
            Err(_) => return Err("public key export failed".into()),
        };
        match fs::write(base.join("verify.der"), der.as_ref()) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let status = match Command::new("openssl")
            .current_dir(base)
            .args([
                "pkeyutl",
                "-verify",
                "-rawin",
                "-pubin",
                "-keyform",
                "DER",
                "-inkey",
                "verify.der",
                "-in",
                "message",
                "-sigfile",
                "signature",
            ])
            .status()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert!(status.success(), "reference verifier rejected {tag}");
    }
    Ok(())
}
