//! Authorize unsigned inbox contents again after decryption. Never replay arbitrary requests.
use super::profile::Vault;
use crate::{
    domain::{event::kind::EventKind, record::RecordStatus, text},
    error::SillokError as Error,
    storage::sqlite::writes::Stamp,
};
use serde::{Deserialize, Serialize};
use sillok_core::{client::Mutation, task::Change};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
pub(crate) enum Submission {
    Work(Stamp, Vec<EventKind>),
    Save(Uuid, Vec<Mutation>, jiff::Timestamp),
}

fn invalid() -> Error {
    Error::invalid("invalid_submission", "Only new records can be queued.")
}

impl Submission {
    /// The only permitted amendment is the initial body of the immediately preceding creation.
    fn targets(&self, work: Uuid) -> Result<(Uuid, Vec<Uuid>), Error> {
        let mut ids = Vec::new();
        let archive = match self {
            Self::Work(_, events) => {
                let mut previous = None;
                for event in events {
                    match event {
                        EventKind::TaskRecorded {
                            record_id,
                            text: title,
                            status,
                            tags,
                            ..
                        }
                        | EventKind::ObjectiveAdded {
                            record_id,
                            text: title,
                            status,
                            tags,
                            ..
                        } => {
                            if *status == RecordStatus::Retracted
                                || text::entry(title.clone()).is_err()
                                || text::tags(tags.clone()).is_err()
                            {
                                return Err(invalid());
                            }
                            if let EventKind::TaskRecorded {
                                purpose: Some(value),
                                ..
                            } = event
                                && text::detail(value.clone(), "purpose").is_err()
                            {
                                return Err(invalid());
                            }
                            ids.push(Uuid::from_bytes(record_id.as_bytes()));
                            previous = Some(*record_id);
                        }
                        EventKind::RecordAmended {
                            record_id,
                            note: Some(note),
                            text: None,
                            status: None,
                            purpose: None,
                            tags: None,
                            clear_purpose: false,
                            clear_note: false,
                        } if previous.take() == Some(*record_id)
                            && text::detail(note.clone(), "body").is_ok() => {}
                        _ => return Err(invalid()),
                    }
                }
                if ids.len() > crate::commands::batch::MAX_LINES {
                    return Err(invalid());
                }
                work
            }
            Self::Save(archive, changes, _) => {
                if changes.len() > 128 || archive.is_nil() {
                    return Err(invalid());
                }
                for change in changes {
                    match &change.change {
                        Change::Save { base: None, item } if !change.id.is_nil() => {
                            if let Err(error) = item.validate() {
                                return Err(error.into());
                            }
                            ids.push(item.id);
                        }
                        _ => return Err(invalid()),
                    }
                }
                *archive
            }
        };
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        if count == 0 || ids.len() != count || ids[0].is_nil() {
            return Err(invalid());
        }
        Ok((archive, ids))
    }

    /// Check client-supplied application batches before acknowledging them.
    pub(super) fn validate(&self) -> Result<(), Error> {
        match self.targets(Uuid::nil()) {
            Ok(_) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// The exclusive profile owner serializes this check with the atomic append. A crash
    /// between commit and unlink leaves all targets present, so replay cannot overwrite edits.
    pub(super) fn apply(self, vault: &mut Vault) -> Result<(), Error> {
        let (archive, ids) = match self.targets(vault.work) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let keys = match serde_json::to_string(&ids) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match vault.conn.query_row(
            "SELECT count(*) FROM json_each(?1) JOIN item
             ON item_archive_id=?2 AND item_id=unhex(value,'-')",
            rusqlite::params![keys, archive],
            |row| row.get::<_, i64>(0),
        ) {
            Ok(0) => {}
            Ok(n) if n == ids.len() as i64 => {
                // Application IDs come from the caller. A different operation targeting
                // an existing item is a collision, not a successful retry.
                if let Self::Save(_, changes, _) = &self {
                    let ops: Vec<_> = changes.iter().map(|m| m.id).collect();
                    let ops = match serde_json::to_string(&ops) {
                        Ok(value) => value,
                        Err(error) => return Err(error.into()),
                    };
                    return match vault.conn.query_row(
                        "SELECT count(*) FROM json_each(?1) JOIN ledger
                         ON ledger_archive_id=?2 AND ledger_id=unhex(value,'-')",
                        rusqlite::params![ops, archive],
                        |row| row.get::<_, i64>(0),
                    ) {
                        Ok(found) if found == n => Ok(()),
                        Ok(_) => Err(invalid()),
                        Err(error) => Err(error.into()),
                    };
                }
                return Ok(());
            }
            Ok(_) => return Err(invalid()),
            Err(error) => return Err(error.into()),
        }
        match self {
            Self::Work(mut stamp, events) => {
                // Preserve the submission day even if the owner unlocks tomorrow.
                stamp.backfilled = true;
                let mut store = match vault.work_store() {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                match store.append_all(stamp, events) {
                    Ok(_) => Ok(()),
                    Err(error) => Err(error),
                }
            }
            Self::Save(archive, changes, now) => match vault.commit(archive, changes, now) {
                Ok(_) => Ok(()),
                Err(error) => Err(error),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        local::{
            api::{Reply, Request},
            channel,
        },
        vault::work_fixtures::{fixture, save},
    };
    use sillok_core::client::Ref;

    #[test]
    fn application_creates_wait_and_edits_stay_locked() -> Result<(), Error> {
        let (_dir, mut vault, _) = match fixture() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let key = Ref {
            archive: vault.personal(),
            item: Uuid::now_v7(),
        };
        let request = |base| Request::Save {
            archive: key.archive,
            mutations: vec![Mutation {
                id: Uuid::now_v7(),
                change: save(key.item, None, base, "Pending"),
            }],
        };
        assert!(matches!(
            channel::submit(vault.path(), request(None)),
            Ok(Reply::Queued)
        ));
        assert!(
            matches!(channel::submit(vault.path(),request(Some(3))),Err(error) if error.code()=="vault_locked")
        );
        assert!(vault.detail(key).is_err());
        if let Err(error) = vault.drain_inbox() {
            return Err(error);
        }
        let detail = match vault.detail(key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(detail.item.title, "Pending");
        let forged = Submission::Save(
            key.archive,
            vec![Mutation {
                id: Uuid::now_v7(),
                change: save(key.item, None, Some(detail.version.as_u128()), "Overwrite"),
            }],
            jiff::Timestamp::now(),
        );
        assert!(forged.apply(&mut vault).is_err());
        assert!(matches!(vault.detail(key),Ok(current) if current.version==detail.version));
        Ok(())
    }
}
