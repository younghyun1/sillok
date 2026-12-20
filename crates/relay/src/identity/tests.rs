//! Authentication contracts exercised independently of deployment and PostgreSQL.
use super::{
    budget::Budget, codes, credential::Secret, gate::Gate, otp, password, protocol::Request,
    secrets::Keys,
};
use crate::error::{Error, Result};
use jiff::Timestamp;
use sillok_link::origin::Origin;
use std::net::{IpAddr, Ipv6Addr};
use totp_rs::Totp;
use uuid::Uuid;
use zeroize::Zeroizing;

/// A generated deployment key is never needed to run unit tests.
fn keys() -> Result<Keys> {
    Keys::load(&data_encoding::BASE64URL_NOPAD.encode(&[4; 32]))
}

#[test]
fn account_identifiers_are_canonical_and_bounded() -> Result<()> {
    let keys = match keys() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let name = match Gate::name(" Alice.S-4_5 ".to_owned()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let canonical = match Gate::name("alice.s-4_5".to_owned()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(keys.subject(&name), keys.subject(&canonical));
    for invalid in [
        "",
        "a",
        "a1",
        ".owner",
        "a/b",
        "alice smith",
        "âbc",
        "alice@example.test",
    ] {
        assert!(Gate::name(invalid.to_owned()).is_err());
    }
    assert!(Gate::name("a".repeat(48)).is_ok());
    assert!(Gate::name("a".repeat(49)).is_err());
    assert!(Keys::load("invalid").is_err());
    Ok(())
}

#[test]
fn credential_type_owner_and_deployment_are_authenticated() -> Result<()> {
    let keys = match keys() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let other = match Keys::load(&data_encoding::BASE64URL_NOPAD.encode(&[5; 32])) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let owner = Uuid::now_v7();
    let mut sealed = match keys.wrap(owner, "totp", b"example") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let raw = match keys.open(owner, "totp", &sealed) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(raw.as_slice(), b"example");
    assert!(keys.open(owner, "argon2id", &sealed).is_err());
    assert!(keys.open(Uuid::now_v7(), "totp", &sealed).is_err());
    assert!(other.open(owner, "totp", &sealed).is_err());
    sealed.truncate(sealed.len() / 2);
    assert!(keys.open(owner, "totp", &sealed).is_err());
    Ok(())
}

#[test]
fn login_uses_sealed_argon2id_and_preserves_spaces() -> Result<()> {
    let keys = match keys() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let name = match Gate::name("tester".into()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let owner = Uuid::now_v7();
    let password =
        match password::normalize(Zeroizing::new(" synthetic cafe\u{301} fixture 47 ".into())) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
    assert_eq!(password.as_str(), " synthetic café fixture 47 ");
    for weak in ["p@ssword", "abababababababab", "                "] {
        assert!(matches!(
            password::create(&keys, owner, &name, weak),
            Err(Error::Password)
        ));
    }
    assert!(password::normalize(Zeroizing::new("🚀".repeat(257))).is_err());
    let stored = match password::create(&keys, owner, &name, &password) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let phc = match keys.open(owner, "argon2id", &stored) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(phc.starts_with(b"$argon2id$v=19$m=32768,t=3,p=1$"));
    assert!(matches!(
        password::verify(&keys, owner, &password, Some(&stored)),
        Ok(None)
    ));
    assert!(matches!(
        password::verify(&keys, owner, password.trim(), Some(&stored)),
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        password::verify(&keys, owner, &password, None),
        Err(Error::Unauthorized)
    ));
    Ok(())
}

#[test]
fn recovery_codes_are_independent_per_owner_and_allow_grouping() -> Result<()> {
    let keys = match keys() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let owner = Uuid::now_v7();
    let (codes, digests) = match codes::generate(&keys, owner) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!((codes.len(), digests.len()), (10, 10));
    assert_eq!(
        digests
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        10
    );
    for (code, digest) in codes.iter().zip(&digests) {
        let grouped = Secret(format!("{}- {}", &code.0[..6], &code.0[6..]).to_lowercase());
        let same = match codes::digest(&keys, owner, &grouped) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let other = match codes::digest(&keys, Uuid::nil(), code) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(&same, digest);
        assert_ne!(other, same);
    }
    assert!(codes::digest(&keys, owner, &Secret("1".repeat(26))).is_err());
    Ok(())
}

#[test]
fn otp_verification_records_the_step_actually_used() -> Result<()> {
    let keys = match keys() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let owner = Uuid::now_v7();
    let name = match Gate::name("tester".into()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let pair = match otp::enroll(&keys, owner, &name, Vec::new()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(pair.key.0.len(), 52);
    assert_eq!(pair.pixels.0.len(), pair.width * pair.width);
    let totp = match Totp::from_url(&pair.uri.0) {
        Ok(value) => value,
        Err(_) => return Err(Error::Invalid),
    };
    let timestamp = 1_800_000_000;
    let code = Secret(totp.generate(timestamp).to_string());
    let now = match Timestamp::from_second(timestamp as i64 + 30) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let verified = match otp::verify(&keys, owner, &pair.pending.seed, &code, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(verified, timestamp as i64 / 30);
    assert!(otp::verify(&keys, owner, &pair.pending.seed, &Secret("123".into()), now).is_err());
    assert!(otp::verify(&keys, Uuid::nil(), &pair.pending.seed, &code, now).is_err());
    Ok(())
}

#[tokio::test]
async fn budget_shares_ipv6_network_limits_and_bounds_memory() -> Result<()> {
    let budget = match Budget::new() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    use crate::service::limit::Peer;
    for tail in 0..super::budget::ATTEMPT_BURST as u16 {
        match budget.source(
            Peer::Network(IpAddr::V6(Ipv6Addr::new(
                0x2001, 0xdb8, 0, 1, 0, 0, 0, tail,
            ))),
            true,
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let same = Peer::Network(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 1, 1, 2, 3, 4)));
    assert!(matches!(budget.source(same, true), Err(Error::Busy)));
    assert!(budget.source(same, false).is_ok());
    for _ in 0..super::budget::ACCOUNT_BURST {
        match budget.user(&[1; 32]) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    assert!(matches!(budget.user(&[1; 32]), Err(Error::Busy)));
    let permits = match budget.hashing.try_acquire_many(2) {
        Ok(value) => value,
        Err(_) => return Err(Error::Invalid),
    };
    assert!(matches!(
        password::work(&budget, || Ok(())).await,
        Err(Error::Busy)
    ));
    drop(permits);
    assert!(password::work(&budget, || Ok(())).await.is_ok());
    Ok(())
}

#[test]
fn account_actions_reject_client_selected_redirects_and_unknown_fields() {
    for raw in [
        r#"{"action":"open","state":null,"redirect":"https://outside.example"}"#,
        r#"{"action":"recover","name":"a","first":"x","actor":"another"}"#,
        r#"{"action":"authenticate","credential":{}}"#,
    ] {
        assert!(serde_json::from_str::<Request>(raw).is_err());
    }
}

#[test]
fn passkeys_are_bound_to_the_exact_dns_origin() -> Result<()> {
    let key = data_encoding::BASE64URL_NOPAD.encode(&[2; 32]);
    let dns = match Origin::parse("https://app.example.org:8443") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let gate = match Gate::new(&dns, &key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(gate.webauthn.is_some());
    let ip = match Origin::parse("https://192.0.2.1:8443") {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(Gate::new(&ip, &key).is_err());
    Ok(())
}
