//! Generate local browser bindings with the exact tool version used by the WASM crate.
use crate::process::{cargo, copy, run};
use std::{env, io, process::Command};

/// Use a development profile with symbols in the host target directory only.
pub(crate) fn stage() -> io::Result<()> {
    let bindgen = match env::var_os("WASM_BINDGEN") {
        Some(path) => path,
        None => "wasm-bindgen".into(),
    };
    match run(cargo().args([
        "build",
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
    match run(Command::new(&bindgen).args([
        "--target",
        "web",
        "--out-dir",
        "platform/web/src/wasm",
        "--out-name",
        "sillok",
        "target/wasm32-unknown-unknown/debug/sillok_browser.wasm",
    ])) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match run(Command::new(bindgen).args([
        "--target",
        "web",
        "--out-dir",
        "platform/web/src/wasm",
        "--out-name",
        "canvas",
        "target/wasm32-unknown-unknown/debug/sillok_web_canvas.wasm",
    ])) {
        Ok(_) => {}
        Err(error) => return Err(error),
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
