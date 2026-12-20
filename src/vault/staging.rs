//! The partial copy is private, encrypted and unusable as a live profile.
//! The schema transition and removal of the progress table commit together.
use super::{
    attestation::{self, changed},
    cipher, conversion, files,
    migration::{Journal, Observer, Progress},
    schema, transfer,
};
use crate::{error::SillokError as Error, storage::path::with_suffix};
use rusqlite::Connection;
use sillok_wire::box_key::Key;
use std::path::Path;
use tempfile::NamedTempFile;

/// The published file is either a complete new profile or a resumable v3 target.
pub(super) fn prepare(
    path: &Path,
    journal: &mut Journal,
    old: Option<&Connection>,
    key: &Key,
) -> Result<(), Error> {
    let file = match NamedTempFile::new_in(files::parent(path)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut conn = match cipher::connect(file.path(), key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let copying = match old {
        Some(source) => {
            let version = match conversion::version(source) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            version == 3
        }
        None => false,
    };
    let tx = match conn.transaction() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if copying {
        match transfer::prepare(&tx, journal) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    } else {
        match conversion::populate(old, &tx) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match super::rollback::remember(&tx, journal, key) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match schema::initialize(&tx, path, journal.header.profile) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match tx.commit() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    drop(conn);
    if !copying {
        let digest = match files::digest(file.path()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        journal.encrypted = Some(digest);
    }
    let stage = with_suffix(path, &format!(".stage-{}", journal.header.profile));
    match files::publish(file, &stage, false) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    journal.publish(path, key, false)
}

/// A crash may occur after committing initialization but before writing the
/// journal digest. Verify the encrypted profile rather than initializing twice.
pub(super) fn finish(
    path: &Path,
    journal: &mut Journal,
    old: Option<&Connection>,
    key: &Key,
    watch: &mut Observer<'_>,
) -> Result<(), Error> {
    if journal.encrypted.is_some() {
        return Ok(());
    }
    let source = match old {
        Some(source) => source,
        None => return Err(changed()),
    };
    let stage = with_suffix(path, &format!(".stage-{}", journal.header.profile));
    let mut conn = match cipher::connect(&stage, key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let copying = match conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='migration')",
        [],
        |row| row.get::<_, bool>(0),
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if copying {
        match transfer::resume(source, &mut conn, journal, watch) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let stamp = match attestation::source(&conn, key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if Some(stamp) != journal.source {
            return Err(changed());
        }
        match conversion::fingerprint(&conn) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match journal.check_settings(path, key) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let tx = match conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match super::rollback::remember(&tx, journal, key) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match schema::initialize(&tx, path, journal.header.profile) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match tx.execute_batch("DROP TABLE migration;") {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match watch(Progress::Indexed) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match schema::verify(&conn, journal.header.profile) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match journal.check_import(&conn, key) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    drop(conn);
    let digest = match files::digest(&stage) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    journal.encrypted = Some(digest);
    journal.publish(path, key, true)
}
