//! Compare encodings through real HTTPS, including a cross-version replay and cache read.
use crate::{Result, cache_drill, packet::Producer};
use serde_json::Value;
use sillok_link::client::User;
use sillok_wire::transfer::{Delivery, Range};
use uuid::Uuid;

/// Replay each signed request with the other representation. Operation identity
/// must come from its canonical bytes, independent of HTTP representation.
pub async fn compare(
    producer: &mut Producer,
    user: &User<'_>,
    other: &User<'_>,
    samples: u16,
) -> Result<Vec<Value>> {
    let mut times = Vec::with_capacity(3);
    for count in [1, 32, 128] {
        let (_, request) = match producer.prepare(count) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let size = match user.codec().upload(&request) {
            Ok(value) => value.len(),
            Err(error) => return Err(error.into()),
        };
        let accepted = match user.upload(&request).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let replay = match other.upload(&request).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if replay.cursor != accepted.cursor
            || replay.receipts != accepted.receipts
            || replay.receipts.len() != count
        {
            return Err(anyhow::anyhow!("cross-version replay changed receipts"));
        }
        let range = Range {
            generation: producer.cursor.generation,
            after: producer.cursor.position,
            through: Some(accepted.cursor.position),
        };
        let mut result =
            match cache_drill::repeat(user, producer.scope.stream, range, count, samples).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
        result["upload_bytes"] = size.into();
        times.push(result);
        producer.cursor = accepted.cursor;
    }
    Ok(times)
}

/// The grant is identical, but the other codec must get a separate cache entry.
pub async fn cross_read(
    other: &User<'_>,
    stream: Uuid,
    range: Range,
    expected: Delivery,
) -> Result<()> {
    let actual = match other.page(stream, range).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let bytes = match other.codec().delivery(&actual) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match other.codec().delivery(&expected) {
        Ok(value) if value == bytes => Ok(()),
        Ok(_) => Err(anyhow::anyhow!("cross-version page mismatch")),
        Err(error) => Err(error.into()),
    }
}
