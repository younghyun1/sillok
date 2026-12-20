//! Test a standalone host without relying on a live database or package manager.
use super::manual::Setup;
use clap::Parser;
use std::{fs, io, os::unix::fs::PermissionsExt, path::Path};

fn generate(output: &Path, flags: &[&str]) -> io::Result<()> {
    let mut args = vec![
        std::ffi::OsStr::new("sillok-setup"),
        "--directory".as_ref(),
        output.as_os_str(),
        "--origin".as_ref(),
        "https://tasks.example.org:8443".as_ref(),
    ];
    args.extend(flags.iter().map(std::ffi::OsStr::new));
    let setup = match Setup::try_parse_from(args) {
        Ok(value) => value,
        Err(error) => return Err(io::Error::other(error)),
    };
    setup.create()
}

#[test]
fn host_setup_separates_peer_roles_and_does_not_replace_secrets() -> io::Result<()> {
    let root = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let output = root.path().join("service space");
    match generate(
        &output,
        &[
            "--postgres-socket",
            "/var/run/postgresql",
            "--postgres-port",
            "6432",
        ],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let settings = match fs::read_to_string(output.join("relay.conf")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(settings.contains("SILLOK_LISTEN=127.0.0.1:8443\n"));
    assert!(settings.contains("SILLOK_PAGE_STORE=memory\n"));
    assert!(!settings.contains("PASSWORD"));
    let serving = match fs::read_to_string(output.join("foreground.env")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(serving.contains("runtime.dsn'"));
    assert!(!serving.contains("migrator"));
    assert!(!output.join("push.secret").exists());
    for role in ["runtime", "migrator"] {
        let dsn = match fs::read_to_string(output.join(format!("{role}.dsn"))) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(
            dsn,
            format!("host='/var/run/postgresql' port=6432 dbname=sillok user=sillok_{role}\n")
        );
    }
    let account = match fs::read(output.join("account.key")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(account.len(), 43);
    assert!(generate(&output, &[]).is_err());
    let after = match fs::read(output.join("account.key")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(account, after);
    assert!(!output.join("compose.env").exists());
    assert!(!output.join("valkey.secret").exists());
    Ok(())
}

#[test]
fn preparing_push_never_enables_a_provider_or_reuses_the_account_secret() -> io::Result<()> {
    let root = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let output = root.path().join("host");
    match generate(&output, &["--prepare-push"]) {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    let path = output.join("push.secret");
    let push = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => return Err(error),
    };
    assert_eq!(push.len(), 43);
    match path.metadata() {
        Ok(meta) => assert_eq!(meta.permissions().mode() & 0o777, 0o400),
        Err(error) => return Err(error),
    }
    match fs::read(output.join("account.key")) {
        Ok(account) => assert!(account != push),
        Err(error) => return Err(error),
    }
    for name in ["foreground.env", "relay.conf"] {
        match fs::read_to_string(output.join(name)) {
            Ok(env) => assert!(!env.contains("SILLOK_PUSH_KEY_FILE")),
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[test]
fn socket_only_host_is_private_and_creates_a_restricted_cache_acl() -> io::Result<()> {
    let root = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let output = root.path().join("host");
    match generate(
        &output,
        &[
            "--socket",
            "/run/relay/relay.sock",
            "--valkey-socket",
            "/run/pages/cache.sock",
        ],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let settings = match fs::read_to_string(output.join("relay.conf")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(settings.contains("SILLOK_LISTEN=off\n"));
    assert!(settings.contains("SILLOK_PAGE_STORE=tiered\n"));
    let files = match fs::read_dir(&output) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for item in files {
        let entry = match item {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let meta = match entry.metadata() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(meta.permissions().mode() & 0o777, 0o400);
    }
    let secret = match fs::read_to_string(output.join("valkey.secret")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let acl = match fs::read_to_string(output.join("valkey.acl")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(!acl.contains(&secret));
    assert!(acl.contains("-@all +getrange +set"));
    Ok(())
}

#[test]
fn malformed_paths_do_not_leave_a_partial_install() -> io::Result<()> {
    let root = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let output = root.path().join("host");
    for option in [
        &["--assets", "/opt/a'bad"][..],
        &["--postgres-socket", "/tmp/../tmp/x"][..],
        &["--listen", "127.0.0.1:0"][..],
        &["--socket", "relay.sock"][..],
        &["--socket", "/run/lab\nfile"][..],
        &["--socket", "/run/chosen", "--valkey-socket", "/run/chosen"][..],
    ] {
        assert!(generate(&output, option).is_err());
        assert!(!output.exists());
    }
    Ok(())
}
