//! Observe window processes from outside the renderer. Wait for submitted frames, never a fixed delay.
use crate::{
    Result,
    metrics::Distribution,
    process::{Programs, Running},
    resources::Sample,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    process::Stdio,
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

/// Receive feedback while the main thread waits with a finite timeout.
fn read(receiver: &Receiver<(Instant, String)>, deadline: u64) -> Result<(Instant, String)> {
    match receiver.recv_timeout(Duration::from_secs(deadline)) {
        Ok(line) => Ok(line),
        Err(error) => Err(anyhow::Error::new(error).context("missing window observation, build the desktop with --features probe and supply a display")),
    }
}

fn window(programs: &Programs<'_>, helper: u32, turns: u16, idle: u32) -> Result<(u64, Value)> {
    let mut command = programs.command(&programs.sibling("sillok-desktop"), &programs.profile);
    command
        .env("SILLOK_PROBE_TURNS", turns.to_string())
        .env("SILLOK_PROBE_IDLE", idle.to_string())
        .stdout(Stdio::piped());
    let (send, receive) = mpsc::sync_channel(2);
    let start = Instant::now();
    let child = match command.spawn() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut process = Running(child);
    let Some(pipe) = process.0.stdout.take() else {
        return Err(anyhow::anyhow!("missing window output"));
    };
    let pid = process.0.id();
    let reader = thread::Builder::new()
        .name("window-marks".into())
        .spawn(move || {
            for line in BufReader::new(pipe).lines().take(256) {
                let Ok(line) = line else { break };
                if line.starts_with("SILLOK_") && send.send((Instant::now(), line)).is_err() {
                    break;
                }
            }
        });
    let reader = match reader {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mark, first) = match read(&receive, 45) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if first != "SILLOK_FRAME" {
        return Err(anyhow::anyhow!("first populated frame missing"));
    }
    let first_us = mark.duration_since(start).as_micros() as u64;
    let opened = Sample::child(pid);
    let (last, result) = match read(&receive, 45 + u64::from(turns) * 2) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(raw) = result.strip_prefix("SILLOK_IDLE ") else {
        return Err(anyhow::anyhow!("unexpected timing output"));
    };
    let (times, cache): (Vec<u64>, String) = match serde_json::from_str(raw) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if times.len() != usize::from(turns) {
        return Err(anyhow::anyhow!("incomplete navigation trace"));
    }
    let (before, after) = if idle > 0 {
        let capture = || json!({"desktop":Sample::child(pid),"helper":Sample::child(helper)});
        let before = capture();
        let interval =
            Duration::from_secs(u64::from(idle)).saturating_sub(Duration::from_millis(80));
        thread::sleep(interval.saturating_sub(last.elapsed()));
        (before, capture())
    } else {
        (Value::Null, Value::Null)
    };
    let status = match process.0.wait() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if reader.join().is_err() || !status.success() {
        return Err(anyhow::anyhow!("window terminated abnormally"));
    }
    let report = json!({"opened":opened,"turns":Distribution::report(times),"cache":cache,"idle_seconds":idle,"before":before,"after":after});
    Ok((first_us, report))
}

/// A first process after seeding a database is still likely to have a warm filesystem cache.
pub fn collect(
    programs: &Programs<'_>,
    helper: u32,
    launches: u16,
    turns: u16,
    idle: u32,
) -> Result<Value> {
    let (first, _) = match window(programs, helper, 0, 0) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut timings = Vec::with_capacity(launches.into());
    for _ in 0..launches {
        let (launch, _) = match window(programs, helper, 0, 0) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        timings.push(launch);
    }
    let (_, last) = match window(programs, helper, turns, idle) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(json!({"first_us":first,"warm":Distribution::report(timings),"navigation":last}))
}
