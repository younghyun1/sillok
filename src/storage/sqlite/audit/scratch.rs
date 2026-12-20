//! Disposable projection workspace. No user text is ever staged on disk in
//! plaintext. Keep the key only in the active connection, then unlink on drop.
use crate::error::SillokError as Error;
#[cfg(not(target_arch = "wasm32"))]
use crate::vault::{cipher, files};
use rusqlite::Connection;
#[cfg(not(target_arch = "wasm32"))]
use sillok_wire::box_key::Key;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use tempfile::NamedTempFile;

/// Drop the SQLite connection before deleting the underlying file on Windows.
pub(super) struct Scratch {
    pub db: Connection,
    #[cfg(not(target_arch = "wasm32"))]
    _file: NamedTempFile,
}

impl Scratch {
    /// The journal is disabled only on the disposable file. The source retains
    /// its normal durability, transaction and read isolation settings.
    pub fn create(source: &Connection) -> Result<Self, Error> {
        #[cfg(target_arch = "wasm32")]
        let db = {
            let _ = source;
            let memory = match Connection::open_in_memory() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            match memory.pragma_update(None, "max_page_count", 16384) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            memory
        };
        #[cfg(not(target_arch = "wasm32"))]
        let (file, db) = {
            let temp = match source.path() {
                Some(path) if !path.is_empty() => {
                    NamedTempFile::new_in(files::parent(Path::new(path)))
                }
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
            (file, db)
        };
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
        Ok(Self {
            db,
            #[cfg(not(target_arch = "wasm32"))]
            _file: file,
        })
    }
}
