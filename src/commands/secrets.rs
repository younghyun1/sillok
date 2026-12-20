//! Terminal and piped credentials. No implicit prompts on regular CLI reads or writes.

use crate::{error::SillokError as Error, vault::files};
use sillok_wire::local::Kit;
use std::{
    io::{BufRead, Read, Write},
    path::Path,
};
use zeroize::Zeroizing;

/// Password input is bounded before handing it to the memory-hard KDF.
pub fn password(stdin: bool, prompt: &str) -> Result<Zeroizing<String>, Error> {
    let mut line = if stdin {
        let mut value = Zeroizing::new(String::new());
        match std::io::stdin().lock().take(4098).read_line(&mut value) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        if value.ends_with('\n') {
            value.pop();
            if value.ends_with('\r') {
                value.pop();
            }
        }
        value
    } else {
        let value = match rpassword::prompt_password(prompt) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Zeroizing::new(value)
    };
    if line.is_empty() || line.len() > 4096 || line.contains('\0') {
        line.clear();
        return Err(Error::invalid(
            "password_input",
            "Expected a non-empty password of at most 4096 bytes.",
        ));
    }
    Ok(line)
}

/// A pipe is already a deliberate non-interactive input, so it consumes just one line.
pub fn new_password(stdin: bool) -> Result<Zeroizing<String>, Error> {
    let first = match password(stdin, "New vault password: ") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !stdin {
        let confirmation = match password(false, "Repeat password: ") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if first != confirmation {
            return Err(Error::invalid("password_mismatch", "Passwords differ."));
        }
    }
    Ok(first)
}

/// Write the sole offline credential without any overwrite, then verify its complete canonical round trip.
pub fn create_kit(path: &Path) -> Result<Kit, Error> {
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut file = match tempfile::NamedTempFile::new_in(files::parent(path)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let text = kit.reveal();
    match file.write_all(text.as_bytes()) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match files::publish(file, path, false) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let check = match read_kit(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if check.reveal() != text {
        return Err(Error::operation(
            "kit_verification",
            "The recovery kit could not be verified.",
        ));
    }
    Ok(kit)
}

/// Read the exact canonical recovery credential, never a path from an IPC client.
pub fn read_kit(path: &Path) -> Result<Kit, Error> {
    let bytes = match files::read(path, 256) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let bytes = Zeroizing::new(bytes);
    let value = match std::str::from_utf8(&bytes) {
        Ok(value) => value,
        Err(_) => return Err(Error::invalid("kit_format", "Invalid recovery kit.")),
    };
    let kit = match Kit::parse(value) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(kit)
}
