//! Account and database credentials belong only in a new private directory.

use super::deploy;
use std::{fs, io, os::unix::fs::PermissionsExt};

#[test]
fn deployment_is_exclusive_and_separates_secrets() -> io::Result<()> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let output = dir.path().join("server");
    let app = "https://sillok.example.org";
    for invalid in [
        "https://127.0.0.1",
        "http://other.test",
        "https://other.test/signin/",
        "https://user@other.test",
    ] {
        assert!(deploy::create(&output, invalid).is_err());
        assert!(!output.exists());
    }
    match deploy::create(&output, app) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let metadata = match output.metadata() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(metadata.permissions().mode() & 0o777, 0o700);
    assert!(deploy::create(&output, app).is_err());
    let secret = match fs::read_to_string(output.join("account.key")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(secret.len(), 43);
    let push = match fs::read_to_string(output.join("push.secret")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(push != secret);
    let valkey = match fs::read_to_string(output.join("valkey.secret")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let acl = match fs::read_to_string(output.join("valkey.acl")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(valkey != secret && valkey != push && valkey.len() == 43);
    assert!(!acl.contains(&valkey));
    assert!(acl.contains("~sillok:pages:v1:* -@all +getrange +set"));
    assert!(deploy::valkey(&output).is_err());
    let preserved = match fs::read_to_string(output.join("valkey.secret")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(preserved == valkey);
    let env = match fs::read_to_string(output.join("compose.env")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(!env.contains(&secret));
    assert!(env.contains("SILLOK_ORIGIN=https://sillok.example.org"));
    let runtime = match fs::read(output.join("runtime.secret")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let migration = match fs::read(output.join("migrator.secret")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(runtime != migration);
    assert!(secret.as_bytes() != runtime && secret.as_bytes() != migration);
    Ok(())
}

#[test]
fn recovery_is_temporary_and_separate_from_service_secrets() -> io::Result<()> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let normal = dir.path().join("server");
    let isolated = dir.path().join("recovery");
    match deploy::create(&normal, "https://sillok.example.org") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(!normal.join("recovery.dsn").exists());
    assert!(deploy::recovery(&normal).is_err());
    match deploy::recovery(&isolated) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(deploy::recovery(&isolated).is_err());
    let metadata = match isolated.metadata() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(metadata.permissions().mode() & 0o777, 0o700);
    let env = match fs::read_to_string(isolated.join("recovery.env")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let dsn = match fs::read_to_string(isolated.join("recovery.dsn")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let password = match fs::read_to_string(isolated.join("recovery.secret")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(password.len(), 43);
    assert!(dsn.contains("user=sillok_recovery") && dsn.ends_with(&password));
    assert!(env.starts_with("SILLOK_RECOVERY_SECRETS=") && !env.contains(&password));
    assert!(env.contains("SILLOK_RECOVERY_PROJECT=sillok-restore-"));
    assert!(!isolated.join("account.key").exists() && !isolated.join("runtime.dsn").exists());
    Ok(())
}

#[test]
fn wal_archiving_requires_explicit_private_and_non_overwriting_enrollment() -> io::Result<()> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let output = dir.path().join("server");
    assert!(deploy::wal(dir.path()).is_err());
    match deploy::create(&output, "https://sillok.example.org") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let path = output.join("wal.key");
    assert!(!path.exists());
    match fs::set_permissions(&output, fs::Permissions::from_mode(0o750)) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(deploy::wal(&output).is_err());
    assert!(!path.exists());
    match fs::set_permissions(&output, fs::Permissions::from_mode(0o700)) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match deploy::wal(&output) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let original = match fs::read(&path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(matches!(data_encoding::HEXLOWER.decode(&original), Ok(bytes) if bytes.len()==32));
    assert!(deploy::wal(&output).is_err());
    let stored = match fs::read(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(stored == original);
    let env = match fs::read(output.join("compose.env")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(!env.windows(original.len()).any(|chunk| chunk == original));
    Ok(())
}
