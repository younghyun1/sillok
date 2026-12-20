//! Disposable projection workspace. No user text is ever staged on disk in
//! plaintext. Keep the key only in the active connection, then unlink on drop.
use crate::{
    error::SillokError as Error,
    vault::{cipher, files},
};
use rusqlite::Connection;
use sillok_wire::box_key::Key;
use std::path::Path;
use tempfile::NamedTempFile;

/// Drop the SQLite connection before deleting the underlying file on Windows.
pub(super) struct Scratch {
    pub db: Connection,
    _file: NamedTempFile,
}

impl Scratch {
    /// The journal is disabled only on the disposable file. The source retains
    /// its normal durability, transaction and read isolation settings.
    pub fn create(source: &Connection) -> Result<Self, Error> {
        let temp = match source.path() {
            Some(path) if !path.is_empty() => NamedTempFile::new_in(files::parent(Path::new(path))),
            _ => NamedTempFile::new(),
        };
        let file = match temp {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let key = match Key::random() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let db = match cipher::connect(file.path(), &key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        drop(key);
        let sql="PRAGMA journal_mode=OFF;
            PRAGMA synchronous=OFF;
            PRAGMA cache_size=-2048;
            CREATE TABLE node(
                node_id BLOB PRIMARY KEY,
                node_parent_id BLOB,
                node_ancestor_id BLOB,
                node_moved_ms INTEGER,
                node_birth BLOB NOT NULL
            ) STRICT, WITHOUT ROWID;
            CREATE INDEX node_parent_idx ON node(node_parent_id) WHERE node_parent_id IS NOT NULL;
            CREATE INDEX node_remaining_idx ON node(node_ancestor_id) WHERE node_ancestor_id IS NOT NULL;
            CREATE TABLE edit(
                edit_record_id BLOB NOT NULL,
                edit_position INTEGER NOT NULL,
                edit_body BLOB NOT NULL,
                PRIMARY KEY(edit_record_id,edit_position)
            ) STRICT, WITHOUT ROWID;
            CREATE TABLE movement(
                movement_position INTEGER PRIMARY KEY,
                movement_id BLOB NOT NULL,
                movement_record_id BLOB NOT NULL,
                movement_target_id BLOB,
                movement_at_ms INTEGER NOT NULL
            ) STRICT;
            BEGIN;";
        match db.execute_batch(sql) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(Self { db, _file: file })
    }
}
