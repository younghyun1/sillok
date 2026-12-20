//! Health counters are independent of the log stream. No file, key or network dependency.

use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

pub(crate) static CURRENT: OnceLock<Arc<Health>> = OnceLock::new();
const HISTORY: usize = 32;

/// Process-lifetime totals and a bounded, clearable window of sanitized messages.
#[derive(Serialize, Deserialize)]
pub struct Report {
    pub capacity: usize,
    pub accepted: u64,
    pub written: u64,
    pub batches: u64,
    pub dropped_full: u64,
    pub dropped_size: u64,
    pub failed: u64,
    pub write_failures: u64,
    pub recent: Vec<serde_json::Value>,
}

#[derive(Default)]
pub(crate) struct Health {
    pub(crate) accepted: AtomicU64,
    pub(crate) written: AtomicU64,
    pub(crate) batches: AtomicU64,
    pub(crate) dropped_full: AtomicU64,
    pub(crate) dropped_size: AtomicU64,
    pub(crate) failed: AtomicU64,
    pub(crate) write_failures: AtomicU64,
    pub(crate) generation: AtomicU64,
    pub(crate) capacity: usize,
    history: Option<Mutex<VecDeque<Vec<u8>>>>,
}

impl Health {
    /// Retain recent lines only for processes without an attached stderr.
    pub(crate) fn new(capacity: usize, retain: bool) -> Self {
        Self {
            capacity,
            history: retain.then(|| Mutex::new(VecDeque::with_capacity(HISTORY))),
            ..Self::default()
        }
    }

    /// Called on the writer thread only. Recycle buffers once the ring fills.
    pub(crate) fn remember(&self, line: &[u8], generation: u64) {
        let history = match &self.history {
            Some(value) => value,
            None => return,
        };
        let mut ring = match history.lock() {
            Ok(value) => value,
            Err(error) => error.into_inner(),
        };
        if self.generation.load(Ordering::Acquire) != generation {
            return;
        }
        let mut bytes = if ring.len() == HISTORY {
            match ring.pop_front() {
                Some(mut value) => {
                    value.clear();
                    value
                }
                None => Vec::new(),
            }
        } else {
            Vec::with_capacity(line.len())
        };
        bytes.extend_from_slice(line);
        ring.push_back(bytes);
    }

    /// Advance the fence under the same lock so a queued event cannot undo a clear.
    pub(crate) fn clear(&self) {
        if let Some(history) = &self.history {
            let mut ring = match history.lock() {
                Ok(value) => value,
                Err(error) => error.into_inner(),
            };
            self.generation.fetch_add(1, Ordering::Release);
            ring.clear();
        }
    }

    /// Snapshot on demand. The queue never holds decoded JSON objects.
    pub(crate) fn report(&self) -> Report {
        let mut recent = Vec::new();
        if let Some(history) = &self.history {
            let ring = match history.lock() {
                Ok(value) => value,
                Err(error) => error.into_inner(),
            };
            recent.reserve(ring.len());
            for line in ring.iter() {
                if let Ok(record) = serde_json::from_slice(line) {
                    recent.push(record);
                }
            }
        }
        Report {
            capacity: self.capacity,
            accepted: self.accepted.load(Ordering::Relaxed),
            written: self.written.load(Ordering::Relaxed),
            batches: self.batches.load(Ordering::Relaxed),
            dropped_full: self.dropped_full.load(Ordering::Relaxed),
            dropped_size: self.dropped_size.load(Ordering::Relaxed),
            failed: self.failed.load(Ordering::Relaxed),
            write_failures: self.write_failures.load(Ordering::Relaxed),
            recent,
        }
    }
}

/// Read only from an authenticated diagnostics command or an in-process health check.
pub fn snapshot() -> Option<Report> {
    CURRENT.get().map(|health| health.report())
}

/// Clear the helper's short history without resetting process-lifetime loss counters.
pub fn clear() {
    if let Some(health) = CURRENT.get() {
        health.clear();
    }
}

impl Report {
    /// Convert the snapshot only when a user opens diagnostics. Latest events appear first.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::with_capacity(self.recent.len() + 1);
        let lost = self
            .dropped_full
            .saturating_add(self.dropped_size)
            .saturating_add(self.failed);
        lines.push(format!(
            "Since startup · {} written · {} batches · {lost} lost",
            self.written, self.batches
        ));
        for event in self.recent.iter().rev() {
            let (Some(at), Some(level)) = (event["timestamp"].as_str(), event["level"].as_str())
            else {
                continue;
            };
            let message = match event["message"]
                .as_str()
                .or_else(|| event["target"].as_str())
            {
                Some(text) => text,
                None => continue,
            };
            let mut line = format!("{at} · {level} · {message}");
            if let Some(code) = event["code"].as_str() {
                line.push_str(" · ");
                line.push_str(code);
            }
            lines.push(line);
        }
        lines
    }
}
