//! Local bare remotes only. The published commit graph is inspected through plumbing commands.

use super::process::{self, Repo};
use crate::error::{Error, Result};
use url::Url;

#[test]
fn only_explicit_noninteractive_urls() {
    for valid in [
        "file:///tmp/sillok.git",
        "https://example.net/archive",
        "ssh://git@example.net/archive",
    ] {
        assert!(process::validate(valid).is_ok());
    }
    for bad in [
        "--upload-pack=x",
        "ext::anything",
        "file://remote/path",
        "https://name:secret@example.net/archive",
        "ssh://-o@example.net/s",
        "https://example.net/r?token=123",
    ] {
        assert!(process::validate(bad).is_err());
    }
}

#[tokio::test]
async fn remote_linear_history_and_competing_pushes() -> Result<()> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(_) => return Err(Error::Git("temp")),
    };
    let remote = match Repo::create(&tmp.path().join("remote.git")).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match remote
        .run(&["init", "--bare", "--quiet", "--template="], &[], 128)
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let url = match Url::from_directory_path(&remote.dir) {
        Ok(value) => value,
        Err(_) => return Err(Error::Git("temp")),
    };
    let a = match Repo::create(&tmp.path().join("a")).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let b = match Repo::create(&tmp.path().join("b")).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let name = "sillok-v2-private";
    let url = url.as_str();
    let first = match a.fetch(url, name, None).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(first.is_none());
    let first = match a.append(None, b"first", name, url).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(root) = first else {
        return Err(Error::Integrity);
    };
    let peer = match b.fetch(url, name, None).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(peer.as_deref(), Some(root.as_str()));
    let second = match a.append(Some(&root), b"second", name, url).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(tip) = second else {
        return Err(Error::Integrity);
    };
    let competing = match b.append(Some(&root), b"competing", name, url).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(competing.is_none());
    let fetched = match b.fetch(url, name, Some(&root)).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(fetched.as_deref(), Some(tip.as_str()));
    let entries = match b.missing(Some(&root), &tip).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(entries, std::slice::from_ref(&tip));
    let body = match b.page(&tip).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(body, b"second");
    let all = match b.missing(None, &tip).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(all, [root, tip]);
    Ok(())
}
