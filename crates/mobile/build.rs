//! Match the NDK runtime used by the target C compiler. Rust links its own
//! builtins with -nodefaultlibs. OpenSSL also needs Clang's emulated TLS on
//! Android 9, even when the developer runs the resulting app on a newer OS.
use std::{env, io, path::Path, process::Command};

fn main() -> io::Result<()> {
    println!("cargo::rerun-if-changed=build.rs");
    if !matches!(env::var("CARGO_CFG_TARGET_OS").as_deref(), Ok("android")) {
        return Ok(());
    }
    let target = match env::var("TARGET") {
        Ok(value) => value.replace('-', "_"),
        Err(error) => return Err(io::Error::other(error)),
    };
    let name = format!("CC_{target}");
    println!("cargo::rerun-if-env-changed={name}");
    println!("cargo::rerun-if-env-changed=RUSTC_LINKER");
    let driver = match env::var_os(&name) {
        Some(value) => Some(value),
        None => env::var_os("RUSTC_LINKER"),
    };
    let Some(cc) = driver else {
        return Err(io::Error::other(
            "Use the Android NDK target compiler to link Sillok.",
        ));
    };
    let output = match Command::new(cc).arg("--print-libgcc-file-name").output() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let path = match std::str::from_utf8(&output.stdout) {
        Ok(value) => value.trim(),
        Err(error) => return Err(io::Error::other(error)),
    };
    if !output.status.success() || path.contains(['\n', '\r']) || !Path::new(path).is_file() {
        return Err(io::Error::other("NDK compiler runtime missing."));
    }
    println!("cargo::rustc-link-arg-cdylib={path}");
    println!("cargo::rustc-link-arg-cdylib=-Wl,-z,defs");
    Ok(())
}
