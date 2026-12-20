//! Serve identical, authorized delivery pages regardless of the selected storage adapters.
use crate::{
    error::{Error, Result},
    repository::changes::{Page, PageCache, Pages, Probe, Read},
};
use bytes::Bytes;

/// A local miss costs no extra transaction. A remote miss starts a fresh read with fresh grants.
/// The second read also resolves an omitted upper bound again if the head advanced.
pub(crate) async fn page(source: &impl Pages, cache: &impl PageCache, read: Read) -> Result<Bytes> {
    let mut page = match source.snapshot(read, |key| cache.probe(key)).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if let Page::Remote(key) = page {
        if let Some(body) = cache.fetch(key).await {
            return Ok(body);
        }
        page = match source.snapshot(read, |_| Probe::Load).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
    }
    match page {
        Page::Hit(body) => Ok(body),
        Page::Loaded(key, body) => {
            if key.after != key.head && body.len() <= sillok_wire::PAGE_LIMIT {
                cache.store(key, &body).await;
            }
            Ok(body)
        }
        Page::Remote(_) => Err(Error::Conflict),
    }
}
