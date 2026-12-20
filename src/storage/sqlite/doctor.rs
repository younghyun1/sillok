//! Store validation: SQLite integrity plus a full replay compared field by
//! field against the projection.

#[cfg(not(target_arch = "wasm32"))]
use super::open::Store;
use super::{audit::replay, records};
use crate::{
    domain::{id::RecordId, record::Record},
    error::SillokError as Error,
};
use rusqlite::Connection;

/// Mismatches listed before the report truncates; keeps output bounded.
const MAX_REPORTED: usize = 20;

/// Result of `doctor`.
#[derive(Debug, Clone, Default)]
pub struct DoctorReport {
    pub integrity: String,
    pub events: usize,
    pub records: usize,
    pub unknown_events: usize,
    pub warnings: Vec<String>,
    pub mismatches: Vec<String>,
    pub mismatch_count: usize,
}

impl DoctorReport {
    /// Valid when SQLite is intact and the projection equals a replay.
    pub fn valid(&self) -> bool {
        self.integrity == "ok" && self.mismatch_count == 0
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Store<'_> {
    /// Keep both sides of the comparison on the same SQLite snapshot.
    pub fn doctor(&self) -> Result<DoctorReport, Error> {
        let tx = match self.conn.unchecked_transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let integrity =
            match tx.query_row("PRAGMA integrity_check(1)", [], |r| r.get::<_, String>(0)) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
        let mut report = match compare(&tx) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        report.integrity = integrity;
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(report)
    }
}

/// Compare bounded record pages with the canonical projection in identifier
/// order. Neither a missing row nor an extra one shifts subsequent comparisons.
pub(crate) fn compare(conn: &Connection) -> Result<DoctorReport, Error> {
    let mut report = DoctorReport {
        integrity: "ok".into(),
        ..DoctorReport::default()
    };
    let mut stored = Stored::default();
    let first = match stored.next(conn) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut actual = first;
    let summary = match replay::project(conn, |expected| {
        while actual
            .as_ref()
            .is_some_and(|record| record.id < expected.id)
        {
            if let Some(record) = &actual {
                report.extra(record.id);
            }
            let following = match stored.next(conn) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            actual = following;
        }
        if let Some(record) = &actual
            && record.id == expected.id
        {
            if record != &expected {
                report.note(|| format!("record `{}` differs from replay", record.id));
            }
            let following = match stored.next(conn) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            actual = following;
        } else {
            report.note(|| format!("record `{}` is missing from the projection", expected.id));
        }
        Ok(())
    }) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    while let Some(record) = actual {
        report.extra(record.id);
        let following = match stored.next(conn) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        actual = following;
    }
    report.events = summary.events;
    report.records = stored.count;
    report.unknown_events = summary.unknown_events;
    report.warnings = summary.warnings;
    Ok(report)
}

impl DoctorReport {
    /// Keep the full count while bounding the rendered diagnostics.
    fn note(&mut self, message: impl FnOnce() -> String) {
        self.mismatch_count += 1;
        if self.mismatches.len() < MAX_REPORTED {
            self.mismatches.push(message());
        }
    }

    /// Report rows without a corresponding creation event.
    fn extra(&mut self, id: RecordId) {
        self.note(|| format!("record `{id}` has no events"));
    }
}

/// One bounded batch includes tags via a single indexed join per page.
#[derive(Default)]
struct Stored {
    after: Option<RecordId>,
    rows: std::vec::IntoIter<Record>,
    count: usize,
    end: bool,
}

impl Stored {
    /// The high key is the final record fetched, independent of comparisons.
    fn next(&mut self, conn: &Connection) -> Result<Option<Record>, Error> {
        if let Some(record) = self.rows.next() {
            return Ok(Some(record));
        }
        if self.end {
            return Ok(None);
        }
        let page = match self.after {
            None => records::load(conn, "ORDER BY r.record_id LIMIT 128", &[]),
            Some(id) => records::load(
                conn,
                "WHERE r.record_id>?1 ORDER BY r.record_id LIMIT 128",
                &[&id],
            ),
        };
        let batch = match page {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.end = batch.len() < 128;
        self.count += batch.len();
        self.after = batch.last().map(|record| record.id);
        self.rows = batch.into_iter();
        Ok(self.rows.next())
    }
}
