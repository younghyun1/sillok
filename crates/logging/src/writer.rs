//! One parked consumer per background process. No periodic flush, polling timer or async runtime.

use crate::{
    Role,
    health::Health,
    record::{self, LINE, Record},
    sink::Sink,
};
use crossbeam_channel::{Receiver, Sender};
use serde::Serialize;
use std::sync::atomic::Ordering::Relaxed;

const BATCH: usize = 32;
const BUFFER: usize = 32 * 1024;

/// A loss notice uses the same sink directly. Logging through tracing here would recurse.
#[derive(Serialize)]
struct Loss {
    timestamp: jiff::Timestamp,
    level: &'static str,
    target: &'static str,
    component: Role,
    message: &'static str,
    dropped: u64,
    failed: u64,
}

/// Write only complete records. A write failure counts the whole unconfirmed batch.
fn submit(sink: &mut impl Sink, health: &Health, bytes: &[u8], count: u64) -> bool {
    match sink.write(bytes) {
        Ok(()) => {
            health.written.fetch_add(count, Relaxed);
            health.batches.fetch_add(1, Relaxed);
            true
        }
        Err(_) => {
            health.failed.fetch_add(count, Relaxed);
            health.write_failures.fetch_add(1, Relaxed);
            false
        }
    }
}

/// Immediate output for short commands that exit without running destructors.
pub(crate) fn direct(mut role: Role, health: &Health, event: &Record) {
    let mut scratch = [0; LINE];
    match record::encode(&mut scratch, event) {
        Some(line) => {
            health.accepted.fetch_add(1, Relaxed);
            health.remember(line, event.generation);
            submit(&mut role, health, line, 1);
        }
        None => {
            health.dropped_size.fetch_add(1, Relaxed);
        }
    }
}

/// Format up to one batch without sleeping for more events. Recycle each slot before I/O.
pub(crate) fn run(
    mut sink: impl Sink,
    role: Role,
    health: &Health,
    input: Receiver<Box<Record>>,
    free: Sender<Box<Record>>,
) {
    let mut buffer = vec![0; BUFFER];
    let mut reported = (0, 0);
    while let Ok(mut event) = input.recv() {
        let mut used = 0;
        let mut count = 0;
        for index in 1..=BATCH {
            match record::encode(&mut buffer[used..], &*event) {
                Some(line) => {
                    health.remember(line, event.generation);
                    used += line.len();
                    count += 1;
                }
                None => {
                    health.dropped_size.fetch_add(1, Relaxed);
                }
            }
            // After subscriber teardown no producer can need a recycled slot.
            if let Err(crossbeam_channel::TrySendError::Full(_)) = free.try_send(event) {
                health.dropped_full.fetch_add(1, Relaxed);
            }
            if index == BATCH || BUFFER - used < LINE * 2 {
                break;
            }
            event = match input.try_recv() {
                Ok(value) => value,
                Err(_) => break,
            };
        }
        let totals = (
            health
                .dropped_full
                .load(Relaxed)
                .saturating_add(health.dropped_size.load(Relaxed)),
            health.failed.load(Relaxed),
        );
        let report = totals != reported && input.is_empty();
        if report {
            let loss = Loss {
                timestamp: jiff::Timestamp::now(),
                component: role,
                level: "WARN",
                target: "sillok_logging",
                message: "Diagnostic records lost",
                dropped: totals.0,
                failed: totals.1,
            };
            if let Some(line) = record::encode(&mut buffer[used..], &loss) {
                used += line.len();
            }
        }
        if used > 0 && submit(&mut sink, health, &buffer[..used], count) && report {
            reported = totals;
        }
    }
}
