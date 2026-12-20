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
