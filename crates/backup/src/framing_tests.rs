//! Exercise binary framing independently of pipe sizes and the installed PostgreSQL version.
use crate::{
    chunk,
    database::PREFIX,
    error::Result,
    framing::{Layout, Restore},
};
use zeroize::Zeroizing;

fn prefix() -> [u8; PREFIX] {
    let mut result = [0; PREFIX];
    result[..12].copy_from_slice(b"PGDMP\x01\x10\x00\x04\x08\x01\x00");
    result
}

/// Generate COPY-like bytes with deterministic order and no embedded control characters.
fn framed(data: &[u8], step: usize) -> Vec<u8> {
    let mut raw = Vec::new();
    for part in data.chunks(step) {
        raw.push(0);
        raw.extend_from_slice(&(part.len() as u32).to_le_bytes());
        raw.extend_from_slice(part);
    }
    raw
}

fn normalize(data: &[u8], width: usize) -> (Zeroizing<Vec<u8>>, Vec<u8>) {
    let mut layout = Layout::new(&prefix());
    let mut input = Vec::new();
    let mut normalized = Vec::new();
    for part in data.chunks(width) {
        input.extend_from_slice(part);
        let (n, pending) = layout.compact(&mut input, false);
        assert!(pending <= 4);
        normalized.extend_from_slice(&input[..n]);
        input.copy_within(n..n + pending, 0);
        input.truncate(pending);
    }
    let (n, pending) = layout.compact(&mut input, true);
    assert_eq!(pending, 0);
    normalized.extend_from_slice(&input[..n]);
    (layout.finish(), normalized)
}

fn rebuild(header: &[u8], normalized: &[u8]) -> Result<Vec<u8>> {
    let mut restore = match Restore::new(header) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut output = Vec::new();
    let mut scratch = Zeroizing::new(Vec::new());
    for part in normalized.chunks(4096) {
        if let Err(error) = restore.expand(part, &mut scratch) {
            return Err(error);
        }
        output.extend_from_slice(&scratch);
    }
    match restore.finish() {
        Ok(()) => Ok(output),
        Err(error) => Err(error),
    }
}

#[test]
fn headers_cross_pipes_and_chunk_edges_without_changing_data() -> Result<()> {
    let mut bytes = framed(&vec![b'A'; 3 * 4096], 4096);
    bytes.extend(framed(&vec![b'B'; 2 * 131072], 131072));
    bytes.extend_from_slice(&[0, 0, 16, 0, 0, 0, 0, 0, 2, 0, 0, 0, 16, 0]);
    let (header, clean) = normalize(&bytes, bytes.len());
    assert_eq!(clean.len(), bytes.len() - 30);
    for width in [1, 2, 3, 4, 5, 4095, 4096, 4101, 131074] {
        let (other, out) = normalize(&bytes, width);
        assert_eq!(header, other);
        assert!(out == clean);
        match rebuild(&other, &out) {
            Ok(result) => assert!(result == bytes),
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[test]
fn reconstruction_refuses_truncation_corruption_and_excessive_counts() {
    let (mut header, mut clean) = normalize(&framed(&vec![9; 8192], 4096), 100);
    let n = header.len();
    assert!(rebuild(&header[..n - 1], &clean).is_err());
    assert!(rebuild(&header, &clean[..4095]).is_err());
    clean[0] ^= 1;
    assert!(rebuild(&header, &clean).is_err());
    clean[0] ^= 1;
    for count in [0u32, u32::MAX] {
        header[n - 4..].copy_from_slice(&count.to_le_bytes());
        assert!(rebuild(&header, &clean).is_err());
    }
}

#[tokio::test]
async fn only_one_sized_frame_is_accepted() -> Result<()> {
    let data = vec![77; chunk::MAX];
    let mut frame = match chunk::compress(&data).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(matches!(chunk::decompress(&frame),Ok(value) if *value==data));
    assert!(chunk::decompress(&frame[..frame.len() - 1]).is_err());
    frame.extend_from_within(..);
    assert!(chunk::decompress(&frame).is_err());
    let huge = match zstd::bulk::compress(&vec![0; chunk::MAX + 1], 1) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(chunk::decompress(&huge).is_err());
    assert!(chunk::compress(&[]).await.is_err());
    Ok(())
}

#[test]
fn insertion_reuses_distant_chunks_in_both_postgres_layouts() -> Result<()> {
    let mut data = vec![0u8; 8 * chunk::MAX];
    blake3::Hasher::new().finalize_xof().fill(&mut data);
    for byte in &mut data {
        *byte = b'a' + *byte % 26;
    }
    for step in [4096, 131072] {
        let (_, before) = normalize(&framed(&data, step), 24576);
        let mut changed = Vec::from(b"one more row\n");
        changed.extend_from_slice(&data);
        let (_, after) = normalize(&framed(&changed, step), 131072);
        let mut previous = std::collections::HashSet::new();
        let mut reused = 0;
        for (i, mut rest) in [before.as_slice(), after.as_slice()]
            .into_iter()
            .enumerate()
        {
            while !rest.is_empty() {
                let n = match chunk::cut(rest) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let id = blake3::hash(&rest[..n]);
                if i == 0 {
                    previous.insert(id);
                } else if previous.contains(&id) {
                    reused += n;
                }
                rest = &rest[n..];
            }
        }
        assert!(reused > 6 * chunk::MAX);
    }
    Ok(())
}
