//! A bounded, cursor-checked page. The writer still verifies author signatures and decrypts every item.
use crate::{
    Error, OBJECT_LIMIT, Result,
    protocol::Cursor,
    transfer::{Delivery, Range},
};

/// There is deliberately no mutable view or unchecked deserializer. The cursor and proof indexes
/// are valid only for the bytes checked at ingress.
pub struct Download {
    page: Delivery,
    next: Cursor,
}

impl Download {
    /// Count actual wire bytes including whitespace. A parser round trip can hide an oversized response.
    pub fn decode(raw: &[u8], range: Range) -> Result<Self> {
        if raw.len() > OBJECT_LIMIT {
            return Err(Error::Limit);
        }
        let page = match serde_json::from_slice::<Delivery>(raw) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Self::checked(page, range, raw.len())
    }

    /// Both representations use the actual received size and identical proof checks.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn decode_as(raw: &[u8], range: Range, codec: crate::codec::Codec) -> Result<Self> {
        match codec {
            crate::codec::Codec::Json => Self::decode(raw, range),
            crate::codec::Codec::BinaryV1 => {
                let page = match crate::codec::binary(raw) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Self::checked(page, range, raw.len())
            }
        }
    }

    /// Local fixtures and restoration tools can supply an owned page without retaining its encoding.
    pub fn local(page: Delivery, range: Range) -> Result<Self> {
        match crate::json_size::count(&page) {
            Ok(size) => Self::checked(page, range, size),
            Err(error) => Err(error),
        }
    }

    /// Check the captured high-water position, continuity, proof coverage and the correct byte cap.
    fn checked(page: Delivery, range: Range, size: usize) -> Result<Self> {
        if range.through.is_some_and(|through| page.head != through) {
            return Err(Error::Scope);
        }
        let after = Cursor {
            generation: range.generation,
            position: range.after,
        };
        let next = match page.next(after, size) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self { page, next })
    }

    /// Consuming the capability also releases the constraint on mutating the message.
    pub fn into_parts(self) -> (Delivery, Cursor) {
        (self.page, self.next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn enforce_actual_wire_limits_and_pinned_head() -> Result<()> {
        let generation = Uuid::now_v7();
        let range = Range {
            generation,
            after: 7,
            through: Some(7),
        };
        let after = Cursor {
            generation,
            position: 7,
        };
        let page = Delivery {
            after,
            head: 7,
            entries: Vec::new(),
            proofs: Vec::new(),
        };
        let mut raw = match serde_json::to_vec(&page) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let download = match Download::decode(&raw, range) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(download.into_parts().1, after);
        let local = match Download::local(page, range) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(local.into_parts().1, after);
        assert!(
            Download::decode(
                &raw,
                Range {
                    through: Some(9),
                    ..range
                }
            )
            .is_err()
        );
        assert!(Download::decode(&raw, Range { after: 6, ..range }).is_err());
        assert!(
            Download::decode(
                &raw,
                Range {
                    generation: Uuid::now_v7(),
                    ..range
                }
            )
            .is_err()
        );
        raw.resize(OBJECT_LIMIT + 1, b' ');
        assert!(matches!(Download::decode(&raw, range), Err(Error::Limit)));
        Ok(())
    }
}
