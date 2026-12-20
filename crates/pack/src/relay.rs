//! Stage a standalone TLS relay, its sign-in page and optional browser application.
use super::process::{cargo, copy, run};
use std::{env, fs, io, path::Path};

/// Linux uses the same static executable on a host and in a container. Apple hosts run a native build.
pub fn stage(web: bool, manual: bool) -> io::Result<()> {
    let triple = match (env::consts::OS, env::consts::ARCH, manual) {
        ("macos", _, true) => None,
        (_, "x86_64", _) => Some("x86_64-unknown-linux-musl"),
        (_, "aarch64", _) => Some("aarch64-unknown-linux-musl"),
        _ => return Err(io::Error::other("Unsupported relay target")),
    };
    let mut build = cargo();
    build.args([
        "build",
        "--locked",
        "-p",
        "sillok-relay",
        "--features",
        "quic,valkey",
    ]);
    let mut binaries = Path::new("target").to_path_buf();
    if let Some(target) = triple {
        build.args(["--target", target]);
        binaries.push(target);
    }
    match run(&mut build) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    if manual {
        let mut setup = cargo();
        setup.args([
            "build",
            "--locked",
            "-p",
            "sillok-pack",
            "--bin",
            "sillok-setup",
            "-p",
            "sillok-backup",
            "--bin",
            "sillok-backup",
        ]);
        if let Some(target) = triple {
            setup.args(["--target", target]);
        }
        match run(&mut setup) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    binaries.push("debug");
    let staging = match tempfile::tempdir_in("target") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let folder = staging.path().join("bundle");
    let assets = folder.join("web");
    match fs::create_dir_all(&assets) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match copy(binaries.join("sillok-relay"), folder.join("sillok-relay")) {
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
    if manual {
        return super::host::archive(&folder, &binaries);
    }
    let context = Path::new("target/relay");
    let previous = staging.path().join("previous");
    if context.exists() {
        match fs::rename(context, &previous) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    if let Err(error) = fs::rename(&folder, context) {
        if previous.exists() && fs::rename(&previous, context).is_err() {
            eprintln!("Previous relay retained in {}", staging.keep().display());
        }
        return Err(error);
    }
    match staging.close() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    println!("Staged relay in {}", context.display());
    Ok(())
}

/// Reject symlinks and extra files from development servers or unexpected source-map output.
pub(super) fn tree(from: &Path, to: &Path) -> io::Result<()> {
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
