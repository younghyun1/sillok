//! Bounded v3 workload generator used by both process and in-memory timing tools.
use super::fixtures::MARK;
use crate::Result;
use jiff::Timestamp;
use sillok::{
    domain::{
        event::{context::WorkContext, kind::EventKind},
        id::RecordId,
        record::RecordStatus,
        time::Timestamp as WorkTime,
    },
    storage::sqlite::{
        open::{OpenMode, Store},
        writes::Stamp,
    },
};
use std::path::Path;
/// A tree ten levels deep every 512 records. Only roots have no parent.
/// Keep every batch small even when the requested scale is a million events.
pub fn populate(path: &Path, events: u32, now: Timestamp) -> Result<()> {
    let open = match Store::open(path, OpenMode::Create) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(mut store) = open else {
        return Err(anyhow::anyhow!("missing synthetic store"));
    };
    for start in (0..events).step_by(256) {
        let mut changes = Vec::with_capacity(256);
        for n in start..events.min(start + 256) {
            let record_id = record(n);
            let level = n % 512;
            let parent_id = if level == 0 {
                None
            } else {
                Some(record(n - level + (level - 1).min(9)))
            };
            let tag = match n % 32 {
                0 => "rare",
                1..=4 => "finance",
                5..=12 => "개인",
                _ => "frequent",
            };
            let tags = vec![tag.into(), format!("list-{}", n % 50)];
            let status = if n % 5 == 1 {
                RecordStatus::Completed
            } else {
                RecordStatus::Active
            };
            let text = if n == 17 {
                format!("{MARK} · Zürich")
            } else {
                format!("Review {n} · 노트 · Καλημέρα")
            };
            changes.push(if level < 10 {
                EventKind::ObjectiveAdded {
                    record_id,
                    parent_id,
                    text,
                    tags,
                    status,
                }
            } else {
                EventKind::TaskRecorded {
                    record_id,
                    parent_id,
                    text,
                    tags,
                    status,
                    purpose: None,
                }
            });
        }
        let at = WorkTime::from_millis(now.as_millisecond() - i64::from(events - start) * 60_000);
        let stamp = Stamp {
            event_at: at,
            recorded_at: at,
            backfilled: true,
            actor: "lab".into(),
            context: WorkContext {
                cwd: Some("/synthetic".into()),
                git_root: Some("/synthetic".into()),
                ..WorkContext::default()
            },
        };
        match store.append_all(stamp, changes) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// This prefix belongs to the isolated fixture and retains UUIDv7 ordering.
fn record(n: u32) -> RecordId {
    RecordId::from_bytes((0x019bf700000073af8000000000000000_u128 | u128::from(n)).to_be_bytes())
}
