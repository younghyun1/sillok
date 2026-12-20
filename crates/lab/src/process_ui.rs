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
    path::Path,
    process::Stdio,
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

/// Timing knobs specific to windowed trials.
#[derive(clap::Args)]
pub(super) struct WindowTrial {
    #[arg(long,default_value_t=100,value_parser=clap::value_parser!(u16).range(1..=1000))]
    launches: u16,
    #[arg(long,default_value_t=1000,value_parser=clap::value_parser!(u16).range(0..=10000))]
    turns: u16,
    #[arg(long,default_value_t=300,value_parser=clap::value_parser!(u32).range(0..=86400))]
    idle: u32,
    /// Additional Linux launches with only the private executable evicted. Requires fincore and a disk-backed --parent.
    #[cfg(target_os = "linux")]
    #[arg(long,default_value_t=0,requires="desktop",value_parser=clap::value_parser!(u16).range(0..=100))]
    cold_images: u16,
}

/// Receive feedback while the main thread waits with a finite timeout.
fn read(receiver: &Receiver<(Instant, String)>, deadline: u64) -> Result<(Instant, String)> {
    match receiver.recv_timeout(Duration::from_secs(deadline)) {
        Ok(line) => Ok(line),
        Err(error) => Err(anyhow::Error::new(error).context("missing window observation, build the desktop with --features probe and supply a display")),
    }
}

/// Start the clock after any cache preparation, immediately before spawning the process.
fn window(
    programs: &Programs<'_>,
    executable: &Path,
    helper: u32,
    turns: u16,
    idle: u32,
) -> Result<(u64, Value)> {
    let mut command = programs.command(executable, &programs.profile);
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
pub fn collect(programs: &Programs<'_>, helper: u32, trial: WindowTrial) -> Result<Value> {
    let executable = programs.sibling("sillok-desktop");
    let (first, _) = match window(programs, &executable, helper, 0, 0) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut timings = Vec::with_capacity(trial.launches.into());
    for _ in 0..trial.launches {
        let (launch, _) = match window(programs, &executable, helper, 0, 0) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        timings.push(launch);
    }
    #[cfg(target_os = "linux")]
    let cold =
        match super::process_cold::collect(&executable, programs.home, trial.cold_images, |path| {
            match window(programs, path, helper, 0, 0) {
                Ok((time, _)) => Ok(time),
                Err(error) => Err(error),
            }
        }) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
    #[cfg(not(target_os = "linux"))]
    let cold = Value::Null;
    let (_, last) = match window(programs, &executable, helper, trial.turns, trial.idle) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(
        json!({"first_us":first,"warm":Distribution::report(timings),"navigation":last,"cold_executable":cold}),
    )
}

/// Validate the full command tree. Flattened argument groups must have unique names.
#[test]
fn command_groups_are_distinct() {
    use clap::CommandFactory;
    crate::Arguments::command().debug_assert();
}
