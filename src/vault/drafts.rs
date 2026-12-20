//! Local encrypted drafts and UI preferences. Never replicated or exported with archive changes.

use super::{archive, profile::Vault};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use sillok_core::{
    Error as Domain,
    client::{Draft, Ref},
    schedule::clock::millis,
};
use uuid::Uuid;

/// Reserved single-editor drafts are kept at a stable address inside Personal.
const WINDOW: Uuid = Uuid::from_u128(1);
const BROWSER: Uuid = Uuid::from_u128(0x5a5f67520902478da44e401ce4756772);

#[derive(serde::Deserialize)]
struct Scope {
    key: Ref,
}
#[derive(serde::Deserialize)]
struct Web {
    editor: Scope,
}

/// A shared editor saved in Personal still belongs to the shared archive.
/// Late saves cannot recreate a withdrawn draft.
fn check(conn: &Connection, key: Ref, account: Uuid, content: &str) -> Result<(), Error> {
    let target = match key.item {
        WINDOW => {
            let scope = match serde_json::from_str::<Scope>(content) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            scope.key
        }
        BROWSER => {
            let scope = match serde_json::from_str::<Web>(content) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            scope.editor.key
        }
        _ => return Ok(()),
    };
    let authority = match archive::access(conn, target.archive, account) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !authority.1.allows(sillok_core::policy::Class::Edit) {
        return Err(Domain::Denied.into());
    }
    Ok(())
}

/// Remove linked drafts in the same transaction as the membership change.
/// Unknown text in older settings cannot block access removal.
pub(super) fn withdraw(conn: &Connection, id: Uuid) -> Result<(), Error> {
    match conn.execute("DELETE FROM draft WHERE draft_archive_id=?1 OR (draft_id IN (?2,?3)
         AND CASE WHEN json_valid(CAST(draft_data AS TEXT)) THEN
         lower(replace(json_extract(CAST(draft_data AS TEXT),CASE draft_id WHEN ?2 THEN '$.key.archive'
         ELSE '$.editor.key.archive' END),'-',''))=lower(hex(?1)) ELSE 1 END)",
        params![id,WINDOW,BROWSER]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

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
        match check(&self.conn, key, self.account, content) {
            Ok(_) => {}
            Err(error) => return Err(error),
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
            params![key.archive,key.item],|r|<(i64,String)>::try_from(r)).optional() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match row {
            Some((modified, content)) => {
                match check(&self.conn, key, self.account, &content) {
                    Ok(_) => {}
                    Err(error) => return Err(error),
                }
                Ok(Some(Draft {
                    key,
                    modified,
                    content,
                }))
            }
            None => Ok(None),
        }
    }
}
