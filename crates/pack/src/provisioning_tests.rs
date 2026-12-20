//! The generated realm and DB credentials are scoped to a brand-new private directory.

use super::deploy;
use std::{fs, io, os::unix::fs::PermissionsExt};

#[test]
fn deployment_is_exclusive_and_has_no_public_enrollment() -> io::Result<()> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let output = dir.path().join("server");
    let app = "https://sillok.example.org";
    let issuer = "https://id.example.org";
    for invalid in [
        app,
        "http://other.test",
        "https://other.test/realms/x",
        "https://user@other.test",
    ] {
        assert!(deploy::create(&output, app, invalid).is_err());
        assert!(!output.exists());
    }
    match deploy::create(&output, app, issuer) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let metadata = match output.metadata() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(metadata.permissions().mode() & 0o777, 0o700);
    assert!(deploy::create(&output, app, issuer).is_err());
    let bytes = match fs::read(output.join("sillok-realm.json")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let realm: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(error) => return Err(io::Error::other(error)),
    };
    assert_eq!(realm["registrationAllowed"], false);
    assert_eq!(realm["webAuthnPolicyPasswordlessRpId"], "id.example.org");
    assert_eq!(
        realm["webAuthnPolicyPasswordlessUserVerificationRequirement"],
        "required"
    );
    let client = &realm["clients"][0];
    assert_eq!(
        client["redirectUris"],
        serde_json::json!(["https://sillok.example.org/v2/auth/callback"])
    );
    assert_eq!(client["directAccessGrantsEnabled"], false);
    let secret = match fs::read_to_string(output.join("client.secret")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(client["secret"].as_str() == Some(secret.as_str()));
    let env = match fs::read_to_string(output.join("compose.env")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(!env.contains(&secret));
    let runtime = match fs::read(output.join("runtime.secret")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let migration = match fs::read(output.join("migrator.secret")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(runtime != migration);
    Ok(())
}
