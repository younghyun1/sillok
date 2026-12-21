//! Link one SQLCipher provider for the workspace and for standalone Cargo installs.
//! Revisit when libsqlite3-sys supports the required SQLCipher source directly.
use std::{env, io};

/// Build scripts run on the host, so select the provider using Cargo's target.
fn main() -> io::Result<()> {
    println!("cargo::rerun-if-changed=build.rs");
    if matches!(env::var("CARGO_CFG_TARGET_ARCH").as_deref(), Ok("wasm32")) {
        // The web worker uses sqlite-wasm-rs with encrypted external persistence.
        return Ok(());
    }
    let os = match env::var("CARGO_CFG_TARGET_OS") {
        Ok(value) => value,
        Err(error) => return Err(io::Error::other(error)),
    };
    let source = sqlcipher_src::source_dir().join(sqlcipher_src::SOURCE_FILE);
    println!("cargo::rerun-if-changed={}", source.display());
    let mut build = cc::Build::new();
    build.file(source).warnings(false);
    // Required SQLCipher codec initialization and the SQLite features used
    // by the vault and earlier database formats. Keep temporary data in memory.
    for name in [
        "SQLITE_CORE",
        "SQLITE_HAS_CODEC",
        "SQLITE_ENABLE_API_ARMOR",
        "SQLITE_ENABLE_COLUMN_METADATA",
        "SQLITE_ENABLE_DBSTAT_VTAB",
        "SQLITE_ENABLE_FTS3",
        "SQLITE_ENABLE_FTS3_PARENTHESIS",
        "SQLITE_ENABLE_FTS5",
        "SQLITE_ENABLE_JSON1",
        "SQLITE_ENABLE_RTREE",
        "SQLITE_ENABLE_STAT4",
        "SQLITE_SOUNDEX",
        "SQLITE_USE_URI",
        "HAVE_ISNAN",
        "_POSIX_THREAD_SAFE_FUNCTIONS",
    ] {
        build.define(name, None);
    }
    for (name, value) in [
        ("SQLITE_THREADSAFE", "1"),
        ("SQLITE_DEFAULT_FOREIGN_KEYS", "1"),
        ("SQLITE_EXTRA_INIT", "sqlcipher_extra_init"),
        ("SQLITE_EXTRA_SHUTDOWN", "sqlcipher_extra_shutdown"),
        ("SQLITE_TEMP_STORE", if os == "android" { "3" } else { "2" }),
        ("HAVE_STDINT_H", "1"),
        ("HAVE_USLEEP", "1"),
    ] {
        build.define(name, value);
    }
    if os != "windows" {
        build.define("HAVE_LOCALTIME_R", None);
    }
    if matches!(env::var("CARGO_CFG_TARGET_VENDOR").as_deref(), Ok("apple")) {
        build.define("SQLCIPHER_CRYPTO_CC", None);
        println!("cargo::rustc-link-lib=framework=Security");
        println!("cargo::rustc-link-lib=framework=CoreFoundation");
    } else {
        let Some(paths) = env::var_os("DEP_OPENSSL_INCLUDE") else {
            return Err(io::Error::other("SQLCipher needs OpenSSL headers"));
        };
        build.includes(env::split_paths(&paths));
        build.define("SQLCIPHER_CRYPTO_OPENSSL", None);
    }
    match build.try_compile("sillok_sqlcipher") {
        Ok(()) => Ok(()),
        Err(error) => Err(io::Error::other(error)),
    }
}
