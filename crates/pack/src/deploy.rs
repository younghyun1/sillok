//! Prepare a new private directory for an isolated relay and optional identity provider.
//! No account is created, and no key is written inside the source tree.

use data_encoding::BASE64URL_NOPAD;
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};
use url::Url;
use zeroize::Zeroizing;

const REALM: &str = include_str!("../../../deployment/keycloak/sillok-realm.json.in");

/// Accept an HTTPS origin only. Exact host names also determine passkey relying-party scope.
fn origin(input: &str) -> io::Result<Url> {
    match Url::parse(input) {
        Ok(url)
            if url.scheme() == "https"
                && url.origin().ascii_serialization() == input
                && url.domain().is_some()
                && url.port() != Some(0) =>
        {
            Ok(url)
        }
        _ => Err(io::Error::other(
            "Use a canonical HTTPS origin with a DNS host and no trailing slash",
        )),
    }
}

fn token() -> io::Result<Zeroizing<String>> {
    let mut key = Zeroizing::new([0; 32]);
    if getrandom::fill(key.as_mut()).is_err() {
        return Err(io::Error::other("Secure random generator unavailable"));
    }
    Ok(Zeroizing::new(BASE64URL_NOPAD.encode(key.as_ref())))
}

/// Each Compose service mounts individual files as different users. Only the owner may traverse the directory.
fn write(dir: &Path, name: &str, value: &str) -> io::Result<()> {
    let path = dir.join(name);
    let mut file = match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match file.write_all(value.as_bytes()) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match file.sync_all() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        match file.set_permissions(fs::Permissions::from_mode(0o444)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// The identity database has a dedicated pinned endpoint on a separate network.
fn cert(dir: &Path) -> io::Result<()> {
    let mut params = match rcgen::CertificateParams::new(vec!["identity-db".into()]) {
        Ok(value) => value,
        Err(error) => return Err(io::Error::other(error)),
    };
    let now = Timestamp::now();
    let expires = match now.checked_add(SignedDuration::from_hours(365 * 24)) {
        Ok(value) => value,
        Err(error) => return Err(io::Error::other(error)),
    };
    let date = |stamp: Timestamp| {
        let day = TimeZone::UTC.to_datetime(stamp).date();
        rcgen::date_time_ymd(i32::from(day.year()), day.month() as u8, day.day() as u8)
    };
    params.not_before = date(now);
    params.not_after = date(expires);
    let key = match rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384) {
        Ok(value) => value,
        Err(error) => return Err(io::Error::other(error)),
    };
    let cert = match params.self_signed(&key) {
        Ok(value) => value,
        Err(error) => return Err(io::Error::other(error)),
    };
    match write(dir, "identity.key", &Zeroizing::new(key.serialize_pem())) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    write(dir, "identity.crt", &cert.pem())
}

/// Provision per-role random credentials and a dedicated socket. Never place DSNs in arguments.
fn database(dir: &Path) -> io::Result<()> {
    let admin = match token() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match write(dir, "database.secret", &admin) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match write(dir, ".gitignore", "*\n") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for role in ["runtime", "migrator"] {
        let secret = match token() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match write(dir, &format!("{role}.secret"), &secret) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let dsn = Zeroizing::new(format!(
            "host=/var/run/postgresql dbname=sillok user=sillok_{role} password={}",
            secret.as_str()
        ));
        match write(dir, &format!("{role}.dsn"), &dsn) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Do not share a database, administrator, TLS key or issuer secret between roles.
fn identity(dir: &Path, app: &str, issuer: &str, rp: &str) -> io::Result<()> {
    let client = match token() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match write(dir, "client.secret", &client) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let json = Zeroizing::new(
        REALM
            .replace("@ORIGIN@", app)
            .replace("@RP@", rp)
            .replace("@CLIENT@", &client),
    );
    match write(dir, "sillok-realm.json", &json) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    drop(json);
    let admin = match token() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let bootstrap = match token() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let password = match token() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match write(dir, "identity.secret", &password) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match write(dir, "identity-admin.secret", &admin) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let config=Zeroizing::new(format!("hostname={issuer}
http-enabled=false
https-certificate-file=/run/secrets/issuer_chain
https-certificate-key-file=/run/secrets/issuer_key
https-protocols=TLSv1.3
db=postgres
db-url=jdbc:postgresql://identity-db:5432/identity?sslmode=verify-full&sslrootcert=/run/secrets/identity_ca
db-username=sillok_identity
db-password={}
bootstrap-admin-username=first-admin
bootstrap-admin-password={}
",password.as_str(),bootstrap.as_str()));
    match write(dir, "issuer.conf", &config) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    cert(dir)
}

/// Refuse pre-existing destinations so rotation never accidentally strands a running installation.
pub(crate) fn create(directory: &Path, app: &str, issuer: &str) -> io::Result<()> {
    if !cfg!(unix) {
        return Err(io::Error::other(
            "Use a Unix host for private deployment files",
        ));
    }
    match origin(app) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let login = match origin(issuer) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let rp = match login.domain() {
        Some(value) if issuer != app => value,
        _ => return Err(io::Error::other("Use separate HTTPS origins")),
    };
    let parent = match directory.parent() {
        Some(value) if directory.is_absolute() => value,
        _ => {
            return Err(io::Error::other(
                "Specify an absolute path to a new private directory",
            ));
        }
    };
    let parent = match parent.canonicalize() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if parent.ancestors().any(|p| p.join(".git").exists()) {
        return Err(io::Error::other(
            "Store credentials outside version control",
        ));
    }
    let path = match directory.to_str() {
        Some(value) if !value.contains(['\n', '\r', '\'']) => value,
        _ => return Err(io::Error::other("Directory is unsuitable for Compose")),
    };
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(directory) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match database(directory) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match identity(directory, app, issuer, rp) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let push = match token() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match write(directory, "push.secret", &push) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    write(
        directory,
        "compose.env",
        &format!(
            "SILLOK_SECRETS='{path}'\nSILLOK_ORIGIN={app}\nSILLOK_ISSUER={issuer}/realms/sillok\n"
        ),
    )
}
