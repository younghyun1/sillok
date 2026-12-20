//! Local encrypted drafts and UI preferences. Never replicated or exported with archive changes.

use super::{archive, profile::Vault};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};
use sillok_core::{
    Error as Domain,
    client::{Draft, Ref},
    schedule::clock::millis,
};

impl Vault {
    /// Explicitly discard an empty draft. Never evict an unsaved user edit silently.
    pub fn draft(&mut self, key: Ref, content: &str, now: Timestamp) -> Result<(), Error> {
        if content.len() > 65536 {
            return Err(Domain::Limit.into());
        }
        match archive::access(&self.conn, key.archive, self.account) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if content.is_empty() {
            match self.conn.execute(
                "DELETE FROM draft WHERE draft_archive_id=?1 AND draft_id=?2",
                params![key.archive, key.item],
            ) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            return Ok(());
        }
        let count=match self.conn.execute("INSERT INTO draft SELECT ?1,?2,?3,?4 WHERE (SELECT count(*) FROM draft)<128 OR EXISTS(
            SELECT 1 FROM draft WHERE draft_archive_id=?1 AND draft_id=?2)
            ON CONFLICT(draft_archive_id,draft_id) DO UPDATE SET draft_modified_ms=?3,draft_data=?4",params![key.archive,key.item,millis(now),content.as_bytes()]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if count == 1 {
            Ok(())
        } else {
            Err(Domain::Limit.into())
        }
    }

    /// Check archive visibility even on a purely local setting.
    pub fn resume(&self, key: Ref) -> Result<Option<Draft>, Error> {
        match archive::access(&self.conn, key.archive, self.account) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let row=match self.conn.query_row("SELECT draft_modified_ms,CAST(draft_data AS TEXT) FROM draft WHERE draft_archive_id=?1 AND draft_id=?2",
            params![key.archive,key.item],|r|Ok((r.get(0),r.get(1)))).optional() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match row {
            Some((Ok(modified), Ok(content))) => Ok(Some(Draft {
                key,
                modified,
                content,
            })),
            Some((Err(error), _) | (_, Err(error))) => Err(error.into()),
            None => Ok(None),
        }
    }
}
