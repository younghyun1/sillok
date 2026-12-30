//! Per-invocation context shared by command handlers.

use std::path::PathBuf;

use jiff::civil::Date;

use crate::cli::output::outcome::Mode;
use crate::context::capture;
use crate::domain::id::RecordId;
use crate::domain::time::Timestamp;
use crate::domain::zone::Zone;
use crate::error::SillokError;
use crate::storage::path::default_store_path;
use crate::storage::sqlite::lookup;
use crate::storage::sqlite::open::{OpenMode, Store};
use crate::storage::sqlite::writes::Stamp;

/// Environment variable naming who records events.
pub const ACTOR_ENV: &str = "SILLOK_ACTOR";

/// Resolved global options.
pub struct Ctx<'a> {
    pub(crate) queue: bool,
    pub vault: Option<&'a mut crate::vault::profile::Vault>,
    pub source: Option<crate::local::work::Source>,
    pub store_path: PathBuf,
    pub zone: Zone,
    /// `--at`, when given.
    pub at: Option<Timestamp>,
    pub now: Timestamp,
    pub full: bool,
    pub mode: Mode,
    pub warnings: Vec<String>,
}

impl<'a> Ctx<'a> {
    /// Resolves the store path, timezone, and `--at`.
    pub fn new(
        store: Option<PathBuf>,
        tz: Option<String>,
        at: Option<String>,
        full: bool,
    ) -> Result<Self, SillokError> {
        let mut warnings = Vec::new();
        let store_path = match store {
            Some(path) if !path.as_os_str().is_empty() => path,
            Some(_) | None => match default_store_path() {
                Ok(value) => value,
                Err(error) => return Err(error),
            },
        };
        let tz = tz.filter(|value| !value.trim().is_empty());
        let zone = match Zone::resolve(tz.as_deref()) {
            Ok((zone, warning)) => {
                if let Some(message) = warning {
                    warnings.push(message);
                }
                zone
            }
            Err(error) => return Err(error),
        };
        let at = match at {
            Some(raw) => match zone.parse_instant(&raw) {
                Ok(value) => Some(value),
                Err(error) => return Err(error),
            },
            None => None,
        };
        Ok(Self {
            vault: None,
            queue: false,
            source: None,
            store_path,
            zone,
            at,
            now: Timestamp::now(),
            full,
            mode: Mode::Compact,
            warnings,
        })
    }

    /// Opens an existing store; `None` when it does not exist yet.
    pub fn open(&mut self) -> Result<Option<Store<'_>>, SillokError> {
        if let Some(vault) = self.vault.as_deref_mut() {
            let store = match vault.work_store() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            return Ok(Some(store));
        }
        let mode = if crate::local::work::legacy_enabled() {
            OpenMode::Existing
        } else {
            OpenMode::Preview
        };
        match Store::open(&self.store_path, mode) {
            Ok(Some(mut store)) => {
                self.warnings.append(&mut store.warnings);
                Ok(Some(store))
            }
            Ok(None) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Opens the store, creating it when missing.
    pub fn open_or_create(&mut self) -> Result<Store<'_>, SillokError> {
        if let Some(vault) = self.vault.as_deref_mut() {
            return vault.work_store();
        }
        if !crate::local::work::legacy_enabled() {
            return Err(crate::local::work::enrollment_required());
        }
        match Store::open(&self.store_path, OpenMode::Create) {
            Ok(Some(mut store)) => {
                self.warnings.append(&mut store.warnings);
                Ok(store)
            }
            Ok(None) => Err(SillokError::datashape(
                "store_missing",
                "store could not be created",
            )),
            Err(error) => Err(error),
        }
    }

    /// Who, when, and where for a new event.
    pub fn stamp(&mut self) -> Stamp {
        if let Some(source) = &mut self.source
            && let Some(stamp) = source.stamp.take()
        {
            return stamp;
        }
        let (context, mut warnings) = capture::capture();
        self.warnings.append(&mut warnings);
        let actor = match std::env::var(ACTOR_ENV) {
            Ok(value) if !value.trim().is_empty() => value.trim().to_string(),
            Ok(_) | Err(_) => "agent".to_string(),
        };
        Stamp {
            event_at: match self.at {
                Some(value) => value,
                None => self.now,
            },
            recorded_at: self.now,
            backfilled: self.at.is_some(),
            actor,
            context,
        }
    }

    /// A record id argument: a full id, or a prefix that names one record.
    /// A full id is not checked against the store; a prefix has to be.
    pub fn record_id(&mut self, raw: &str) -> Result<RecordId, SillokError> {
        let invalid = match RecordId::parse(raw) {
            Ok(id) => return Ok(id),
            Err(error) => error,
        };
        if self.queue {
            return Err(SillokError::invalid(
                "full_id_required",
                "Use a full parent ID while locked.",
            ));
        }
        let digits = match lookup::prefix_digits(raw) {
            Some(value) => value,
            None => return Err(invalid),
        };
        match self.open() {
            Ok(Some(store)) => store.resolve_prefix(raw, &digits),
            Ok(None) => Err(SillokError::RecordNotFound(raw.to_string())),
            Err(error) => Err(error),
        }
    }

    /// An optional record id argument.
    pub fn optional_record_id(
        &mut self,
        raw: Option<&str>,
    ) -> Result<Option<RecordId>, SillokError> {
        match raw {
            Some(value) => match self.record_id(value) {
                Ok(id) => Ok(Some(id)),
                Err(error) => Err(error),
            },
            None => Ok(None),
        }
    }

    /// Local date named by `raw`, or the date of `--at`/now.
    pub fn date(&self, raw: Option<&str>) -> Result<Date, SillokError> {
        match raw {
            Some(value) => self.zone.parse_date(value),
            None => self.zone.date_of(match self.at {
                Some(value) => value,
                None => self.now,
            }),
        }
    }

    /// Parses an optional time bound.
    pub fn instant(&self, raw: Option<&str>) -> Result<Option<Timestamp>, SillokError> {
        match raw {
            Some(value) => match self.zone.parse_instant(value) {
                Ok(parsed) => Ok(Some(parsed)),
                Err(error) => Err(error),
            },
            None => Ok(None),
        }
    }
}
