//! Export complete prior epoch keys only to fully authorized recipients.
use crate::{error::SillokError as Error, vault::profile::Vault};
use rusqlite::params;
use sillok_core::{Error as Domain, policy::Scope};
use sillok_wire::box_key::Key;
use zeroize::Zeroizing;

impl Vault {
    /// Partial-history devices cannot grant an epoch they do not possess.
    pub(super) fn past(&self, scope: Scope) -> Result<Vec<(i64, Key)>, Error> {
        let mut stmt=match self.conn.prepare_cached("SELECT archive_key_epoch,archive_key_secret FROM archive_key
            WHERE archive_key_archive_id=?1 AND archive_key_epoch<=?2 ORDER BY archive_key_epoch LIMIT 129") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut rows = match stmt.query(params![scope.archive, scope.epoch]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut out = Vec::new();
        loop {
            let row = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let Some(row) = row else {
                break;
            };
            let (epoch, secret) = match <(i64, Vec<u8>)>::try_from(row) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let secret = Zeroizing::new(secret);
            if epoch != out.len() as i64 + 1 {
                return Err(Domain::Denied.into());
            }
            let key = match Key::read(&secret) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            out.push((epoch, key));
        }
        if out.len() as i64 != scope.epoch {
            return Err(Domain::Denied.into());
        }
        Ok(out)
    }
}
