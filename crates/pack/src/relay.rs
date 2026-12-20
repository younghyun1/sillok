//! A Linux musl binary and optional production-origin static assets are the only Docker inputs.
use super::process::{cargo, copy, run};
use std::{env, fs, io, path::Path};

/// Generate the container context without invoking a container daemon or installing anything.
pub fn stage(web: bool) -> io::Result<()> {
    let triple = match env::consts::ARCH {
        "x86_64" => "x86_64-unknown-linux-musl",
        "aarch64" => "aarch64-unknown-linux-musl",
        _ => return Err(io::Error::other("Unsupported container target")),
    };
    match run(cargo().args([
        "build",
        "--locked",
        "--target",
        triple,
        "-p",
        "sillok-relay",
        "--features",
        "quic,valkey",
    ])) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let folder = Path::new("target/relay");
    if folder.exists() {
        match fs::remove_dir_all(folder) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let assets = folder.join("web");
    match fs::create_dir_all(&assets) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match copy(
        format!("target/{triple}/debug/sillok-relay"),
        folder.join("sillok-relay"),
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    if web {
        match super::web::stage() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tree(Path::new("platform/web/dist"), &assets) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    } else {
        match super::web::sign_in() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match fs::create_dir(assets.join("signin")) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tree(
            Path::new("platform/web/dist/signin"),
            &assets.join("signin"),
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    println!("Staged {triple} in {}", folder.display());
    Ok(())
}

/// Reject symlinks and extra files from development servers or unexpected source-map output.
fn tree(from: &Path, to: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(from) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for row in entries {
        let entry = match row {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let kind = match entry.file_type() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            match fs::create_dir(&target) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match tree(&entry.path(), &target) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        } else if kind.is_file()
            && matches!(
                target.extension().and_then(|v| v.to_str()),
                Some(
                    "png"
                        | "svg"
                        | "woff2"
                        | "js"
                        | "css"
                        | "wasm"
                        | "webmanifest"
                        | "html"
                        | "ico"
                        | "json"
                )
            )
        {
            match copy(entry.path(), target) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        } else {
            return Err(io::Error::other("Unexpected file in web assets"));
        }
    }
    Ok(())
}
