//! Borrow values for the lifetime of a SQLite row. Only decoded records and
//! protected key material may outlive the statement that supplied them.
use crate::{error::SillokError as Error, vault::archive};
use rusqlite::Row;
use sillok_core::{Error as Domain, policy::Role};

/// A null cell denotes an absent optional value. Other types fail closed.
pub(super) fn optional<'r>(row: &'r Row<'_>, index: usize) -> Result<Option<&'r [u8]>, Error> {
    let value = match row.get_ref(index) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match value.as_blob_or_null() {
        Ok(bytes) => Ok(bytes),
        Err(_) => Err(Domain::Denied.into()),
    }
}

/// Mandatory credentials cannot be missing or substituted with text.
pub(super) fn blob<'r>(row: &'r Row<'_>, index: usize) -> Result<&'r [u8], Error> {
    match optional(row, index) {
        Ok(Some(bytes)) => Ok(bytes),
        Ok(None) => Err(Domain::Denied.into()),
        Err(error) => Err(error),
    }
}

/// Convert a borrowed role label directly to its domain value.
pub(super) fn role(row: &Row<'_>, index: usize) -> Result<Role, Error> {
    let value = match row.get_ref(index) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match value.as_str() {
        Ok(label) => archive::parse_role(label),
        Err(_) => Err(Domain::Denied.into()),
    }
}
