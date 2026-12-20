//! Split the same live stream at arbitrary chunk boundaries.
#![cfg_attr(fuzzing, no_main)]
use bytes::Bytes;
use sillok_link::sse::Parser;
use sillok_wire::transfer::Notice;

/// Stop at the first malformed message. Limit retained results to the size
/// of the input stream, which itself is capped below.
fn collect(raw: &[u8], size: usize) -> Option<Vec<Notice>> {
    let mut parser = Parser::default();
    let mut notices = Vec::new();
    for part in raw.chunks(size) {
        let mut chunk = Bytes::copy_from_slice(part);
        while !chunk.is_empty() {
            let previous = chunk.len();
            match parser.push(&mut chunk) {
                Ok(Some(value)) => notices.push(value),
                Ok(None) => {}
                Err(_) => return None,
            }
            assert!(chunk.len() < previous);
        }
    }
    Some(notices)
}

/// Prefix and suffix force both complete and incomplete event paths.
#[derive_fuzztest::fuzztest]
fn framing(mut input: Vec<u8>, width: u8) {
    input.truncate(16384);
    let mut bytes = b":heartbeat\r\n\r\ndata: {\"type\":\"ready\"}\r\n\r\n".to_vec();
    bytes.extend(input);
    bytes.extend_from_slice(b"\n\ndata:{\"type\":\"reconcile\"}\n\n");
    assert_eq!(
        collect(&bytes, bytes.len()),
        collect(&bytes, usize::from(width) + 1)
    );
}
