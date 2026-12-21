//! No external network, installed service, credentials or private repository is needed.
use crate::{
    database::{self, PREFIX},
    error::{Error, Result},
    files,
    inventory::{BRANCH, Block, Inventory},
    objects, options,
    receipt::{Lease, Receipt},
};
use jiff::Timestamp;
use sillok_git::process::Repo;
use sillok_wire::backup::Signer;
use url::Url;

#[test]
fn destination_inherits_only_the_remote() {
    assert!(
        matches!(options::destination("https://github.com/test/archive.git"),
        Ok(value) if value=="ssh://git@github.com/test/archive.git")
    );
    for raw in [
        "https://example.org/archive",
        "ssh://git:x@example.org/home",
        "https://user:token@github.com/a/b",
        "ext::sh",
        "file://remote/secret",
        "git@github.com:owner/name",
        "ssh://other@example.org/a",
        "https://github.com/o/p?token=x",
    ] {
        assert!(options::destination(raw).is_err());
    }
}

#[test]
fn unknown_postgres_layouts_never_skip_bytes() {
    let mut prefix = [0; PREFIX];
    prefix[..12].copy_from_slice(b"PGDMP\x01\x10\x00\x04\x08\x01\x03");
    assert!(database::header(&prefix));
    assert!(!database::header(&prefix[..PREFIX - 1]));
    for i in 0..11 {
        prefix[i] ^= 1;
        assert!(!database::header(&prefix));
        prefix[i] ^= 1;
    }
}

#[test]
fn publisher_rotation_needs_a_fresh_state_and_an_exact_remote_tip() {
    let parent = "a".repeat(40);
    let other = "b".repeat(40);
    let mut receipt = Receipt::default();
    assert!(receipt.transition(&parent, Some(&parent)).is_ok());
    assert!(receipt.transition(&parent, None).is_err());
    assert!(receipt.transition(&parent, Some(&other)).is_err());
    assert!(receipt.transition("bad", Some("bad")).is_err());
    receipt.acknowledged = Some(parent.to_owned());
    assert!(receipt.transition(&parent, Some(&parent)).is_err());
    receipt.pending = Some(other.to_owned());
    assert!(receipt.transition(&other, Some(&other)).is_err());
    assert!(receipt.transition(&parent, Some(&parent)).is_ok());
    receipt.last_success = Some(Timestamp::now());
    assert!(receipt.transition(&parent, Some(&parent)).is_err());
}

#[test]
fn invalid_hybrid_recipients_fail_before_provisioning() {
    for value in ["", "age1pq1a", "age1invalid", "age1pq1xxx\nsecond"] {
        assert!(!sillok_wire::backup::valid_recipient(value));
    }
}

#[test]
fn receipts_only_accept_the_known_parent_or_lost_push_response() {
    let state = Receipt {
        acknowledged: Some("trusted".into()),
        pending: Some("pushed".into()),
        last_success: None,
    };
    assert!(state.check(Some("trusted")).is_ok());
    assert!(state.check(Some("pushed")).is_ok());
    assert!(state.check(None).is_err());
    assert!(state.check(Some("unknown")).is_err());
    assert!(Receipt::default().check(Some("unknown")).is_err());
}

#[cfg(unix)]
#[test]
fn concurrent_jobs_and_missing_receipts_fail_closed() -> Result<()> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = tmp.path().join("state");
    let lock = match Lease::open(path.to_owned()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(matches!(Lease::open(path.to_owned()), Err(Error::Busy)));
    drop(lock);
    if let Err(error) = std::fs::create_dir(path.join("cache.git"))
        .and_then(|()| std::fs::remove_file(path.join("receipt")))
    {
        return Err(error.into());
    }
    assert!(matches!(Lease::open(path), Err(Error::Integrity)));
    Ok(())
}

#[cfg(unix)]
#[test]
fn credentials_reject_shared_files_symlinks_and_overwrites() -> Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let root = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = root.path().join("secret");
    match files::new_file(&path, b"sensitive") {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    assert!(files::read(&path, true).is_ok());
    assert!(files::new_file(&path, b"replace").is_err());
    let other = root.path().join("alias");
    if let Err(error) = symlink(&path, &other) {
        return Err(error.into());
    }
    assert!(files::read(&other, true).is_err());
    if let Err(error) = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)) {
        return Err(error.into());
    }
    assert!(files::read(&path, true).is_err());
    Ok(())
}

fn sample() -> Inventory {
    let block = |n: &str| Block {
        object: n.repeat(40),
        bytes: 100,
        digest: "2".repeat(64),
        tag: "3".repeat(64),
    };
    Inventory {
        version: 1,
        branch: BRANCH.into(),
        parent: None,
        created: Timestamp::now(),
        header: block("4"),
        body: vec![block("a"), block("b")],
        account: block("5"),
        push: None,
    }
}

#[test]
fn ordered_manifest_requires_both_keys_and_authorized_parent() -> Result<()> {
    let signer = match Signer::read(&[1; 64]) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let pin = match signer.verifier() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (_, bytes) = match sample().sign(&signer, &pin) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(Inventory::read(&bytes, &pin).is_ok());
    let mut current = sample();
    current.version = crate::inventory::CURRENT;
    let (_, framed) = match current.sign(&signer, &pin) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(Inventory::read(&framed, &pin).is_ok());
    let mut unknown = sample();
    unknown.version = 3;
    assert!(unknown.validate().is_err());
    for n in [0, 32] {
        let mut key = [1; 64];
        key[n] = 5;
        let other = match Signer::read(&key).and_then(|s| s.verifier()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert!(Inventory::read(&bytes, &other).is_err());
    }
    let mut document: crate::inventory::Signed = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(_) => return Err(Error::Integrity),
    };
    document.inventory.version = crate::inventory::CURRENT;
    assert!(pin.check(&document.inventory, &document.proof).is_err());
    document.inventory.version = 1;
    document.inventory.body.swap(0, 1);
    assert!(pin.check(&document.inventory, &document.proof).is_err());
    document.inventory.body.swap(0, 1);
    document.inventory.parent = Some("a".repeat(40));
    assert!(pin.check(&document.inventory, &document.proof).is_err());
    Ok(())
}

#[tokio::test]
async fn compare_and_swap_refuses_a_competing_root_and_deleted_branch() -> Result<()> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let remote = match Repo::create(&tmp.path().join("remote.git")).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let local = match Repo::create(&tmp.path().join("cache.git")).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let url = match Url::from_directory_path(&remote.dir) {
        Ok(value) => value,
        Err(()) => return Err(Error::Config),
    };
    for repo in [&remote, &local] {
        match objects::init(repo, None).await {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
    }
    let tree = match local.text(&["mktree"], &[]).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let root = match local.text(&["commit-tree", &tree], b"test").await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let next = match local
        .text(&["commit-tree", &tree, "-p", &root], b"next")
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let target = url.as_str();
    match objects::publish(&local, target, &root, None).await {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    assert!(objects::publish(&local, target, &next, None).await.is_err());
    match remote
        .run(
            &["update-ref", "-d", crate::inventory::REFERENCE, &root],
            &[],
            0,
        )
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert!(
        objects::publish(&local, target, &next, Some(&root))
            .await
            .is_err()
    );
    // A bare Git server can disallow unadvertised objects. A history fetch must find precisely
    // the requested commit, even when the server does not allow a direct fetch of that object.
    match objects::publish(&local, target, &next, None).await {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    for depth in [0, 1, 2, 97] {
        let fresh = match Repo::create(&tmp.path().join(format!("recovery-{depth}.git"))).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match objects::init(&fresh, None).await {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let result = objects::history(&fresh, target, &root, depth).await;
        match depth {
            1 => assert!(matches!(result, Err(Error::History))),
            2 => assert!(result.is_ok()),
            _ => assert!(matches!(result, Err(Error::Config))),
        }
    }
    Ok(())
}
