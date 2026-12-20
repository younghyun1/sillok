//! A bounded, cursor-checked page. The writer still verifies author signatures and decrypts every item.
use crate::{
    Error, OBJECT_LIMIT, Result,
    protocol::Cursor,
    transfer::{Delivery, Range},
};
use std::io::{self, Write};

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

    /// Local fixtures and restoration tools can supply an owned page without retaining its encoding.
    pub fn local(page: Delivery, range: Range) -> Result<Self> {
        let mut count = Size(0);
        match serde_json::to_writer(&mut count, &page) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Self::checked(page, range, count.0)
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

/// A local projection has no HTTP length. Count bytes while encoding without allocating another page.
struct Size(usize);

impl Write for Size {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self.0.saturating_add(bytes.len());
        if self.0 > OBJECT_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "page exceeds transfer limit",
            ));
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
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
