//! Generate the icon subset in Cargo's isolated output directory, leaving sources read-only.

use std::{env, fs, io};

/// The upstream generator writes relative to its process directory.
fn main() -> io::Result<()> {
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
