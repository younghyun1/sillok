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
        } else if kind.is_file() && allowed(&target) {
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

/// Only hashed CSS, script and WASM assets receive compressed representations.
fn allowed(path: &Path) -> bool {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("gz" | "br") => {
            let base = path.with_extension("");
            matches!(
                base.extension().and_then(|ext| ext.to_str()),
                Some("js" | "css" | "wasm")
            ) && path
                .parent()
                .is_some_and(|folder| folder.ends_with("assets"))
        }
        Some(
            "png" | "svg" | "woff2" | "js" | "css" | "wasm" | "webmanifest" | "html" | "ico"
            | "json",
        ) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{Path, allowed};

    #[test]
    fn compression_does_not_admit_arbitrary_archives_or_source_maps() {
        for name in [
            "assets/main-x.js.gz",
            "assets/core-x.wasm.br",
            "signin/assets/app-x.css.br",
            "service.js",
        ] {
            assert!(allowed(Path::new(name)), "{name}");
        }
        for name in [
            "assets/app-x.js.map.gz",
            "index.html.br",
            "service.js.gz",
            "assets/export.gz",
            "assets/vault.js.br.gz",
        ] {
            assert!(!allowed(Path::new(name)), "{name}");
        }
    }
}
