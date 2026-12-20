//! Generate the icon subset in Cargo's isolated output directory, leaving sources read-only.

use std::{env, fs, io};

/// The upstream generator writes relative to its process directory.
fn main() -> io::Result<()> {
    #[cfg(windows)]
    if matches!(
        std::env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("windows")
    ) {
        println!("cargo:rerun-if-changed=../../assets/brand/sillok.ico");
        println!("cargo:rerun-if-changed=../../platform/windows/icon.rc");
        if let Err(error) =
            embed_resource::compile("../../platform/windows/icon.rc", embed_resource::NONE)
                .manifest_optional()
        {
            return Err(std::io::Error::other(error.to_string()));
        }
    }
    println!("cargo:rerun-if-changed=icons.toml");
    let out = match env::var_os("OUT_DIR") {
        Some(value) => value,
        None => return Err(io::Error::other("Missing build output directory")),
    };
    match env::set_current_dir(out) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match fs::write("icons.toml", include_str!("icons.toml")) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match iced_lucide::build("icons.toml") {
        Ok(()) => Ok(()),
        Err(error) => match error {},
    }
}
