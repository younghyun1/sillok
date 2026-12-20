//! Socket and lock files belong to one local deployment, including after restarts.
use super::{listeners::Listeners, socket::Lease};
use crate::error::{Error, Result};
use std::{
    fs::{self, Permissions},
    os::unix::{
        fs::{MetadataExt, PermissionsExt, symlink},
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
};

fn private() -> Result<tempfile::TempDir> {
    let dir = match tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(dir)
}

#[tokio::test]
async fn local_only_releases_path_and_excludes_a_second_owner() -> Result<()> {
    let home = match private() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let path = home.path().join("relay.sock");
    assert!(Listeners::new(None, None).is_err());
    assert!(Listeners::new(None, Some(PathBuf::from("relative"))).is_err());
    assert!(Listeners::new(None, Some(PathBuf::from("/run/../socket"))).is_err());
    let options = match Listeners::new(None, Some(path.clone())) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let serving = match options.bind().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(serving.address().is_none());
    let meta = match fs::symlink_metadata(&path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(meta.mode() & 0o777, 0o600);
    assert!(matches!(Lease::bind(path.clone()), Err(Error::Busy)));
    drop(serving);
    assert!(!path.exists());
    let again = match Lease::bind(path.clone()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    drop(again);
    assert!(!path.exists());
    Ok(())
}

#[test]
fn explicit_group_access_still_excludes_directory_writers_and_outsiders() -> Result<()> {
    let home = match private() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let path = home.path().join("relay.sock");
    for mode in [0o777, 0o755, 0o770] {
        match fs::set_permissions(home.path(), Permissions::from_mode(mode)) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        assert!(matches!(Lease::bind(path.clone()), Err(Error::Config)));
    }
    match fs::set_permissions(home.path(), Permissions::from_mode(0o750)) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let service = match Lease::bind(path.clone()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let meta = match fs::symlink_metadata(&path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(meta.mode() & 0o777, 0o660);
    drop(service);
    Ok(())
}

#[test]
fn does_not_steal_or_unlink_other_files() -> Result<()> {
    let home = match private() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let path = home.path().join("relay.sock");
    let original = match UnixListener::bind(&path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(Lease::bind(path.clone()).is_err());
    let connection = match UnixStream::connect(&path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(connection);
    drop(original);
    match fs::remove_file(&path) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let service = match Lease::bind(path.clone()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match fs::remove_file(&path) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match fs::write(&path, b"keep") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    drop(service);
    assert!(Lease::bind(path.clone()).is_err());
    let bytes = match fs::read(&path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(bytes, b"keep");
    let target = home.path().join("another.sock");
    let lock = home.path().join("another.sock.lock");
    match symlink(&path, &lock) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert!(Lease::bind(target.clone()).is_err());
    match fs::remove_file(&lock) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match fs::write(&lock, b"not ours") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match fs::set_permissions(&lock, Permissions::from_mode(0o600)) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert!(Lease::bind(target).is_err());
    let bytes = match fs::read(&lock) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(bytes, b"not ours");
    Ok(())
}
