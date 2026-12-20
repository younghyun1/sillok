//! Copy to private staging before hashing, so a mutable input cannot race the installer.
use sillok::error::SillokError as Error;
use std::{
    fs::File,
    io::{self, Read, Seek},
    path::Path,
};
use tempfile::NamedTempFile;

/// Only a regular local file with the already authorized length is eligible for staging.
pub fn copy(artifact: &Path, directory: &Path, size: u64) -> Result<NamedTempFile, Error> {
    let input = match File::open(artifact) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let metadata = match input.metadata() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_file() || metadata.len() != size {
        return Err(Error::invalid(
            "update_size",
            "Check package size and file type.",
        ));
    }
    let mut temp = match NamedTempFile::new_in(directory) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match io::copy(&mut input.take(size + 1), &mut temp) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match temp.rewind() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(temp)
}
