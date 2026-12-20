//! Sealed transfers share the session, policy and transport of the authorized directory.
use crate::{
    Error, Result,
    client::{User, open, send},
    io,
};
use reqwest::header::{CONTENT_TYPE, HeaderMap};
use sillok_wire::{
    OBJECT_LIMIT, PAGE_LIMIT,
    codec::Codec,
    download::Download,
    transfer::{Accepted, Delivery, Range, Upload},
};
use uuid::Uuid;

/// Fail closed on duplicate or mismatched representations before reading the body.
fn matches_type(headers: &HeaderMap, codec: Codec) -> bool {
    let mut types = headers.get_all(CONTENT_TYPE).iter();
    let value = match (types.next(), types.next()) {
        (Some(value), None) => value.as_bytes().trim_ascii(),
        _ => return false,
    };
    value.eq_ignore_ascii_case(codec.media_type().as_bytes())
        || codec == Codec::Json && value.eq_ignore_ascii_case(b"application/json; charset=utf-8")
}

impl User<'_> {
    /// Submit only envelopes already persisted in the vault. A large route accepts exactly one.
    pub async fn upload(&self, upload: &Upload) -> Result<Accepted> {
        let codec = self.codec();
        let raw = match codec.upload(upload) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let large = raw.len() > PAGE_LIMIT;
        let stream = upload.checkpoint.scope.stream;
        let kind = if large { "object" } else { "changes" };
        let request = self
            .relay
            .http
            .post(self.relay.origin.api(&format!("streams/{stream}/{kind}")))
            .bearer_auth(&self.session.access)
            .header(reqwest::header::CONTENT_TYPE, codec.media_type())
            .body(raw);
        send(request, 32768).await
    }

    /// Resume from a captured head. The local database authenticates authors and commits the cursor.
    pub async fn page(&self, id: Uuid, range: Range) -> Result<Delivery> {
        let downloaded = match self.download(id, range).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(downloaded.into_parts().0)
    }

    /// Send an immutable checked response to the replica. Avoid re-encoding an entire sealed page.
    pub async fn download(&self, id: Uuid, range: Range) -> Result<Download> {
        let codec = self.codec();
        let request = self
            .get(&format!("streams/{id}/changes"))
            .header(reqwest::header::ACCEPT, codec.media_type())
            .query(&range)
            .timeout(std::time::Duration::from_secs(35));
        let response = match open(request).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match io::check(response.status()) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        if !matches_type(response.headers(), codec) {
            return Err(Error::Integrity);
        }
        let raw = match io::body(response, OBJECT_LIMIT).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let decoded = if raw.len() <= 32 * 1024 {
            Download::decode_as(&raw, range, codec)
        } else {
            match tokio::task::spawn_blocking(move || Download::decode_as(&raw, range, codec)).await
            {
                Ok(value) => value,
                Err(_) => return Err(Error::Integrity),
            }
        };
        match decoded {
            Ok(value) => Ok(value),
            Err(sillok_wire::Error::Scope) => Err(Error::Integrity),
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    #[test]
    fn response_type_is_bound_to_request() {
        let mut headers = HeaderMap::new();
        assert!(!matches_type(&headers, Codec::BinaryV1));
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
        assert!(matches_type(&headers, Codec::Json));
        assert!(!matches_type(&headers, Codec::BinaryV1));
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static(Codec::BinaryV1.media_type()),
        );
        assert!(matches_type(&headers, Codec::BinaryV1));
        assert!(!matches_type(&headers, Codec::Json));
        headers.append(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        assert!(!matches_type(&headers, Codec::BinaryV1));
        assert!(!matches_type(&headers, Codec::Json));
    }
}
