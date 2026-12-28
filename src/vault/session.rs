//! One fixed password window. Reopening validates the original issue time without rewriting it.
use super::{
    credentials::{ownership, read_header},
    files,
    profile::Vault,
};
use crate::{
    error::SillokError as Error,
    storage::path::{remove_if_exists, with_suffix},
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sillok_wire::{
    box_key::{Ciphertext, Key},
    local::Header,
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const DAY_MS: i64 = 86_400_000;

/// The wall clock includes suspend. A backwards adjustment cannot extend a running session.
#[derive(Clone, Copy)]
pub struct Session {
    issued_ms: i64,
    end: Instant,
}

impl Session {
    pub(super) fn new() -> Self {
        Self {
            issued_ms: Timestamp::now().as_millisecond(),
            end: Instant::now() + Duration::from_millis(DAY_MS as u64),
        }
    }

    fn resume(issued_ms: i64, now: i64) -> Option<Self> {
        let age = now.saturating_sub(issued_ms);
        if issued_ms <= 0 || !(0..DAY_MS).contains(&age) {
            return None;
        }
        Some(Self {
            issued_ms,
            end: Instant::now() + Duration::from_millis((DAY_MS - age) as u64),
        })
    }

    /// Absolute timer for OS schedulers, including suspend and wall-clock notifications.
    pub fn deadline_ms(self) -> i64 {
        self.issued_ms.saturating_add(DAY_MS)
    }

    /// Zero is terminal. Callers discard the session before serving any further requests.
    pub fn remaining(self) -> Duration {
        let now = Timestamp::now().as_millisecond();
        if now < self.issued_ms || now >= self.deadline_ms() {
            return Duration::ZERO;
        }
        self.end
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis((self.deadline_ms() - now) as u64))
    }
}

/// Older, unbounded device wrappers intentionally require one new password unlock.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    issued_ms: i64,
    sealed: Ciphertext,
}

fn context(header: &Header, issued_ms: i64) -> Result<Vec<u8>, Error> {
    match serde_json::to_vec(&("sillok-device-unlock-v2", header, issued_ms)) {
        Ok(bytes) => Ok(bytes),
        Err(error) => Err(error.into()),
    }
}

/// Cheap negative check before asking the OS for a credential. Only trusted() authorizes access.
pub fn resumable(path: &Path) -> bool {
    match files::header::<Grant>(&with_suffix(path, ".trusted")) {
        Ok(grant) => Session::resume(grant.issued_ms, Timestamp::now().as_millisecond()).is_some(),
        Err(_) => false,
    }
}

/// Revoke even if the helper has already stopped. Serialize against a simultaneous resume.
pub fn revoke_offline(path: &Path) -> Result<(), Error> {
    let _lock = match ownership(path) {
        Ok(lock) => lock,
        Err(error) => return Err(error),
    };
    remove_if_exists(&with_suffix(path, ".trusted"))
}

impl Vault {
    pub fn session(&self) -> Session {
        self.session
    }

    /// Remove the only local bridge from the independent OS wrapping key to the database.
    pub fn revoke(&self) -> Result<(), Error> {
        remove_if_exists(&with_suffix(self.path(), ".trusted"))
    }

    /// Read the grant under exclusive ownership so a racing lock cannot be undone.
    pub fn trusted(path: &Path, wrapping: &Key) -> Result<Self, Error> {
        let lock = match ownership(path) {
            Ok(lock) => lock,
            Err(error) => return Err(error),
        };
        let header = match read_header(path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let grant: Grant = match files::header(&with_suffix(path, ".trusted")) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let aad = match context(&header, grant.issued_ms) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let bytes = match wrapping.open(&aad, &grant.sealed) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let session = match Session::resume(grant.issued_ms, Timestamp::now().as_millisecond()) {
            Some(value) => value,
            None => return Err(expired()),
        };
        let key = match Key::read(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(bytes);
        let mut vault = match Self::locked(path, header, key, lock) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if session.remaining().is_zero() {
            return Err(expired());
        }
        vault.session = session;
        Ok(vault)
    }

    /// Authenticate the original issue time alongside the password header.
    pub fn remember(&self, wrapping: &Key) -> Result<(), Error> {
        let issued_ms = self.session.issued_ms;
        let aad = match context(&self.header, issued_ms) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let sealed = match wrapping.seal(&aad, self.key.expose()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        files::write(
            &with_suffix(self.path(), ".trusted"),
            &Grant { issued_ms, sealed },
            true,
        )
    }
}

fn expired() -> Error {
    Error::operation(
        "vault_locked",
        "Your 24-hour session ended. Enter your vault password.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_window_rejects_rollback_and_boundary() {
        let now = Timestamp::now().as_millisecond();
        for issued in [0, i64::MIN, i64::MAX, now + 1, now - DAY_MS] {
            assert!(Session::resume(issued, now).is_none());
        }
        let session = Session::resume(now - DAY_MS + 100, now);
        assert!(session.is_some_and(
            |s| s.deadline_ms() == now + 100 && s.remaining() <= Duration::from_millis(100)
        ));
        let expired = Session {
            issued_ms: now,
            end: Instant::now(),
        };
        assert!(expired.remaining().is_zero());
    }
}

#[cfg(test)]
mod grant_tests {
    use super::*;
    use sillok_wire::{box_key::Cost, local::Kit};

    /// Test a real encrypted profile without sleeping or changing the host clock.
    #[test]
    fn reopening_cannot_renew_or_rewrite_a_saved_unlock() -> Result<(), Error> {
        let directory = match tempfile::tempdir() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let path = directory.path().join("profile");
        let sidecar = with_suffix(&path, ".trusted");
        let kit = match Kit::generate() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let password = "synthetic device session test";
        match crate::vault::migration::enroll(&path, password, &kit, false, Cost::PORTABLE) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let mut vault = match Vault::unlock(&path, password) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let wrapping = match Key::random() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        vault.session.issued_ms -= 60_000;
        let deadline = vault.session().deadline_ms();
        if let Err(error) = vault.remember(&wrapping) {
            return Err(error);
        }
        drop(vault);
        assert!(resumable(&path));
        let mut resumed = match Vault::trusted(&path, &wrapping) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(resumed.session().deadline_ms(), deadline);
        let mut grant: Grant = match files::header(&sidecar) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        grant.issued_ms += 30_000;
        if let Err(error) = files::write(&sidecar, &grant, true) {
            return Err(error);
        }
        drop(resumed);
        assert!(resumable(&path));
        assert!(Vault::trusted(&path, &wrapping).is_err());
        resumed = match Vault::unlock(&path, password) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        resumed.session.issued_ms -= DAY_MS;
        if let Err(error) = resumed.remember(&wrapping) {
            return Err(error);
        }
        drop(resumed);
        assert!(!resumable(&path));
        assert!(Vault::trusted(&path, &wrapping).is_err());
        if let Err(error) = files::write(&sidecar, &grant.sealed, true) {
            return Err(error);
        }
        assert!(!resumable(&path));
        assert!(Vault::trusted(&path, &wrapping).is_err());
        if let Err(error) = revoke_offline(&path) {
            return Err(error);
        }
        assert!(!sidecar.exists());
        Ok(())
    }
}
