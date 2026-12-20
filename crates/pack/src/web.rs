//! Generate local browser bindings with the exact tool version used by the WASM crate.
use crate::process::{cargo, copy, run};
use std::{env, ffi::OsStr, io, process::Command};

/// Optimize the browser guest without changing the profile of the host tools or other targets.
pub(crate) fn stage() -> io::Result<()> {
    let bindgen = match env::var_os("WASM_BINDGEN") {
        Some(path) => path,
        None => "wasm-bindgen".into(),
    };
    match run(cargo()
        .env("CARGO_PROFILE_DEV_OPT_LEVEL", "s")
        .env("CARGO_PROFILE_DEV_DEBUG", "0")
        .args([
            "build",
            "--locked",
            "-p",
            "sillok-browser",
            "-p",
            "sillok-web-canvas",
            "--target",
            "wasm32-unknown-unknown",
        ])) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for (name, package) in [
        ("sillok", "sillok_browser"),
        ("canvas", "sillok_web_canvas"),
    ] {
        match bindings(&bindgen, name, package) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    for size in [32, 64, 192, 512] {
        let name = format!("sillok-{size}.png");
        match copy(
            format!("assets/brand/{name}"),
            format!("platform/web/public/brand/{name}"),
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    for action in ["check", "stage", "demo", "signin"] {
        match run(Command::new(npm)
            .current_dir("platform/web")
            .args(["run", action]))
        {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// A relay without the browser vault only needs the native sign-in handoff.
pub(crate) fn sign_in() -> io::Result<()> {
    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    run(Command::new(npm)
        .current_dir("platform/web")
        .args(["run", "signin"]))
}

/// Ship neither Rust symbol names nor tool metadata to the browser.
fn bindings(bindgen: &OsStr, name: &str, package: &str) -> io::Result<()> {
    run(Command::new(bindgen).args([
        "--target",
        "web",
        "--remove-name-section",
        "--remove-producers-section",
        "--out-dir",
        "platform/web/src/wasm",
        "--out-name",
        name,
        &format!("target/wasm32-unknown-unknown/debug/{package}.wasm"),
    ]))
}
