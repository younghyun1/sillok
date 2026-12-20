//! Index native drafts without loading unbounded editor bodies. A slot belongs
//! to a single editor session. Reopening an item cannot erase a previous draft.
use super::{archive, profile::Vault};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::{Connection, params};
use sillok_core::{Error as Domain, client::Ref, policy::Class};
use uuid::Uuid;

/// Short title and modification time only. Resolve the body on selection.
pub struct Saved {
    pub slot: Ref,
    pub title: String,
    pub modified_ms: i64,
}

/// Native editor slots are random v7 UUIDs scoped to their actual archive.
pub(super) fn permitted(
    conn: &Connection,
    account: Uuid,
    profile: Uuid,
    slot: Ref,
) -> Result<(), Error> {
    if slot.item.get_version_num() != 7 || slot.item == profile {
        return Err(Domain::Reference.into());
    }
    let (_, role) = match archive::access(conn, slot.archive, account) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !role.allows(Class::Edit) {
        return Err(Domain::Denied.into());
    }
    Ok(())
}

impl Vault {
    /// A late save from a suspended phone cannot resurrect a revoked editor.
    pub fn shelve(&mut self, slot: Ref, body: &str, now: Timestamp) -> Result<(), Error> {
        match permitted(&self.conn, self.account, self.profile(), slot) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        self.draft(slot, body, now)
    }

    /// Older settings share the draft table. Never parse non-JSON or expose
    /// entries whose live membership no longer allows writing.
    pub fn shelved(&self) -> Result<Vec<Saved>, Error> {
        let mut query=match self.conn.prepare_cached("SELECT draft_archive_id,draft_id,
              substr(json_extract(CAST(draft_data AS TEXT),'$.title'),1,128),draft_modified_ms
            FROM draft JOIN archive ON archive_id=draft_archive_id
            JOIN member ON member_archive_id=archive_id AND member_epoch=archive_epoch
            WHERE member_account_id=?1 AND member_role IN ('owner','editor')
              AND CASE WHEN json_valid(CAST(draft_data AS TEXT)) THEN
                  lower(replace(json_extract(CAST(draft_data AS TEXT),'$.slot'),'-',''))=lower(hex(draft_id))
                  AND lower(replace(json_extract(CAST(draft_data AS TEXT),'$.identity.archive'),'-',''))=lower(hex(draft_archive_id))
                  AND json_type(CAST(draft_data AS TEXT),'$.title')='text' ELSE 0 END
            ORDER BY draft_modified_ms DESC,draft_id LIMIT 128") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let rows = match query.query_map(params![self.account], |row| {
            <(Uuid, Uuid, String, i64)>::try_from(row)
        }) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut result = Vec::new();
        for row in rows {
            let (archive, item, title, modified_ms) = match row {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            result.push(Saved {
                slot: Ref { archive, item },
                title,
                modified_ms,
            });
        }
        Ok(result)
    }
}
