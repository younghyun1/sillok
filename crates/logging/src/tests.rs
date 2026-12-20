//! Real subscriber tests use a local dispatcher so independent tests can run in parallel.

use super::*;
use crossbeam_channel::{Receiver, Sender, bounded};
use std::{fmt, io, sync::atomic::AtomicBool};

const LIMIT: Duration = Duration::from_secs(5);

struct Gate {
    entered: Sender<()>,
    release: Receiver<()>,
}

/// Block the first write until explicitly released. No scheduler-dependent sleeps.
struct Capture {
    send: Sender<Vec<u8>>,
    gate: Option<Gate>,
    fail: bool,
}

impl sink::Sink for Capture {
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        if let Some(gate) = self.gate.take()
            && (gate.entered.send(()).is_err() || gate.release.recv_timeout(LIMIT).is_err())
        {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if std::mem::take(&mut self.fail) {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        match self.send.try_send(data.to_vec()) {
            Ok(()) => Ok(()),
            Err(_) => Err(io::ErrorKind::WouldBlock.into()),
        }
    }
}

struct Fixture {
    health: Arc<Health>,
    logs: tracing::Dispatch,
    driver: Driver,
    writes: Receiver<Vec<u8>>,
    entered: Receiver<()>,
    release: Sender<()>,
}

/// Each fixture owns its writer and all communication has finite capacity.
fn open(block: bool, fail: bool) -> Result<Fixture, Error> {
    let (send, writes) = bounded(64);
    let (notify, entered) = bounded(1);
    let (release, wait) = bounded(1);
    let gate = block.then_some(Gate {
        entered: notify,
        release: wait,
    });
    let health = Arc::new(Health::new(8, true));
    let role = Role::Helper;
    let (queue, driver) = match Queue::open(role, Capture { send, gate, fail }, Arc::clone(&health))
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let layer = Diagnostics {
        role,
        health: Arc::clone(&health),
        queue: Some(queue),
    };
    let logs = tracing::Dispatch::new(tracing_subscriber::registry().with(layer));
    Ok(Fixture {
        health,
        logs,
        driver,
        writes,
        entered,
        release,
    })
}

struct Secret<'a>(&'a AtomicBool);

impl fmt::Debug for Secret<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.store(true, Ordering::Relaxed);
        f.write_str("DO-NOT-RENDER")
    }
}

#[test]
fn structured_and_private_before_formatting() -> Result<(), Error> {
    let ot = match open(false, false) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let called = AtomicBool::new(false);
    let secret = Secret(&called);
    tracing::dispatcher::with_default(&ot.logs, || {
        let _outer = tracing::info_span!("outer",password=?secret).entered();
        let _inner = tracing::info_span!("current", title = "DO-NOT-RENDER").entered();
        tracing::warn!(retryable=true, count=4u64, status=429, elapsed_us=1.5, route="/v2/streams/{id}", code="rate_limit",
            password=?secret, error=?secret, path=?secret, token=?secret, title=?secret, "Delayed");
        tracing::warn!(target:"sql_driver", code=?secret, "DO-NOT-RENDER");
        tracing::info!(target:"sillok_backup::publish", snapshot_id="abc",snapshot_changed=true,remote=?secret,"Published");
    });
    match ot.driver.stop(LIMIT) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let report = ot.health.report();
    assert!(!called.load(Ordering::Relaxed));
    assert_eq!(report.written, 3);
    assert_eq!(report.recent.len(), 3);
    assert_eq!(report.recent[2]["snapshot_id"], "abc");
    assert_eq!(report.recent[2]["snapshot_changed"], true);
    let event = &report.recent[0];
    assert_eq!(event["message"], "Delayed");
    assert_eq!(event["level"], "WARN");
    assert_eq!(event["code"], "rate_limit");
    assert_eq!(event["component"], "helper");
    assert_eq!(event["status"], 429);
    assert_eq!(event["count"], 4);
    assert_eq!(event["elapsed_us"], 1.5);
    assert_eq!(event["retryable"], true);
    assert_eq!(event["span"], "current");
    assert!(event["thread_id"].is_u64());
    assert!(event["span_id"].is_u64());
    assert!(
        event["timestamp"]
            .as_str()
            .is_some_and(|s| s.ends_with('Z') && s.parse::<jiff::Timestamp>().is_ok())
    );
    assert!(report.recent[1].get("message").is_none());
    for bytes in ot.writes.try_iter() {
        let text = String::from_utf8_lossy(&bytes);
        for forbidden in [
            "DO-NOT-RENDER",
            "outer",
            "password",
            "title",
            "fields",
            "spans",
            "token",
        ] {
            assert!(!text.contains(forbidden));
        }
        assert!(text.ends_with('\n'));
    }
    Ok(())
}

#[test]
fn blocked_writer_reserves_space_drains_and_reports_loss_once() -> Result<(), Error> {
    let ot = match open(true, false) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    tracing::dispatcher::with_default(&ot.logs, || tracing::info!("First"));
    assert!(ot.entered.recv_timeout(LIMIT).is_ok());
    tracing::dispatcher::with_default(&ot.logs, || {
        for count in 0..40 {
            tracing::info!(count, "Deferred");
        }
        tracing::error!("Important");
    });
    assert_eq!(ot.health.report().written, 0);
    assert!(ot.release.send(()).is_ok());
    match ot.driver.stop(LIMIT) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let report = ot.health.report();
    assert_eq!(
        (
            report.accepted,
            report.written,
            report.batches,
            report.dropped_full
        ),
        (9, 9, 2, 33)
    );
    assert_eq!(
        report
            .recent
            .last()
            .and_then(|event| event["message"].as_str()),
        Some("Important")
    );
    let bytes: Vec<_> = ot.writes.try_iter().flatten().collect();
    let text = String::from_utf8_lossy(&bytes);
    assert_eq!(text.lines().count(), 10);
    assert_eq!(text.matches("Diagnostic records lost").count(), 1);
    assert!(
        text.lines()
            .all(|line| serde_json::from_str::<serde_json::Value>(line).is_ok())
    );
    Ok(())
}

#[test]
fn clear_fences_in_flight_records_and_reuses_slots() -> Result<(), Error> {
    let ot = match open(true, false) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    tracing::dispatcher::with_default(&ot.logs, || tracing::info!("Old"));
    assert!(ot.entered.recv_timeout(LIMIT).is_ok());
    tracing::dispatcher::with_default(&ot.logs, || tracing::info!("Queued"));
    ot.health.clear();
    tracing::dispatcher::with_default(&ot.logs, || {
        let too_long = "ø".repeat(260);
        for _ in 0..20 {
            tracing::info!(code = too_long.as_str(), "Oversize");
        }
        tracing::info!("Current");
    });
    assert!(ot.release.send(()).is_ok());
    match ot.driver.stop(LIMIT) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let report = ot.health.report();
    assert_eq!(
        (report.written, report.dropped_size, report.dropped_full),
        (3, 20, 0)
    );
    assert_eq!(report.recent.len(), 1);
    assert_eq!(report.recent[0]["message"], "Current");
    Ok(())
}

#[test]
fn bounded_history_retains_only_latest_records() {
    let health = Health::new(8, true);
    for n in 0..100 {
        health.remember(n.to_string().as_bytes(), 0);
    }
    let report = health.report();
    assert_eq!(report.recent.len(), 32);
    assert_eq!(report.recent[0], 68);
    health.clear();
    assert!(health.report().recent.is_empty());
}

#[test]
fn shutdown_budget_and_sink_errors_are_observable() -> Result<(), Error> {
    let ot = match open(true, false) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    tracing::dispatcher::with_default(&ot.logs, || tracing::warn!("Stop"));
    assert!(ot.entered.recv_timeout(LIMIT).is_ok());
    assert!(matches!(
        ot.driver.stop(Duration::ZERO),
        Err(Error::Timeout)
    ));
    assert!(ot.release.send(()).is_ok());
    assert!(ot.writes.recv_timeout(LIMIT).is_ok());
    let failed = match open(false, true) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    tracing::dispatcher::with_default(&failed.logs, || tracing::warn!("Broken pipe"));
    match failed.driver.stop(LIMIT) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let report = failed.health.report();
    assert_eq!(
        (report.written, report.failed, report.write_failures),
        (0, 1, 1)
    );
    Ok(())
}

#[test]
fn saturated_precision_escaping_and_protocol_limits() {
    let mut line = [0; record::LINE];
    let excessive = "\0".repeat(800);
    assert!(record::encode(&mut line, &excessive).is_none());
    let short = "Two\nlines";
    assert_eq!(
        record::encode(&mut line, &short),
        Some(&b"\"Two\\nlines\"\n"[..])
    );
    assert!(record::encode(&mut line[..5], &short).is_none());
    assert!(std::mem::size_of::<record::Record>() <= 1152);
    assert_eq!(Role::Cli.capacity(), 0);
    assert_eq!(Role::Maintenance.capacity(), 0);
}
