//! Local workloads run synchronously before any database service or async runtime is started.
use crate::{
    Result,
    fixtures::{self, DATE, ZONE},
    installation::PASSPHRASE,
    metrics::Distribution,
    resources::Sample,
    workloads::{edits, views},
};
use jiff::Timestamp;
use sillok::{
    storage::path::with_suffix,
    vault::{inspection::Inspection, migration, profile::Vault},
};
use sillok_core::client::Query;
use sillok_wire::{
    box_key::{Cost, Key},
    local::Kit,
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

/// Sizes follow the same distributions. A fresh private directory is created under the specified filesystem.
#[derive(clap::Args)]
pub struct Scale {
    #[arg(long,default_value_t=12500,value_parser=clap::value_parser!(u32).range(12500..=1000000))]
    events: u32,
    #[arg(long,default_value_t=100,value_parser=clap::value_parser!(u16).range(1..=1000))]
    samples: u16,
    #[arg(long,default_value_t=1000,value_parser=clap::value_parser!(u16).range(1..=10000))]
    interactions: u16,
    #[arg(long,default_value_t=30,value_parser=clap::value_parser!(u16).range(1..=100))]
    opens: u16,
    #[arg(long)]
    parent: Option<PathBuf>,
    /// Retain the synthetic store and its plaintext rollback file for isolated process measurements.
    #[arg(long)]
    keep: bool,
    /// Enable synthetic deadlines only for disposable, in-process database measurements.
    #[arg(long, conflicts_with = "keep")]
    reminders: bool,
}

/// Do not conflate reopening a cached file with a physical cold launch.
pub fn measure(scale: Scale) -> Result<()> {
    let parent = match scale.parent {
        Some(p) => p,
        None => std::env::temp_dir(),
    };
    let dir = match crate::isolated::workspace()
        .prefix("sillok-scale-")
        .tempdir_in(&parent)
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = dir.path().join("tasks.db");
    let now = match "2026-12-20T18:00:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let baseline = Sample::capture();
    let started = Instant::now();
    match crate::legacy::populate(&path, scale.events, now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let legacy_ms = started.elapsed().as_millis();
    let report = match Inspection::read(&path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if report.events != Some(i64::from(scale.events)) {
        return Err(anyhow::anyhow!("unexpected legacy size"));
    }
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let start = Instant::now();
    match migration::enroll(&path, PASSPHRASE, &kit, true, Cost::PORTABLE) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    drop(kit);
    let migration_ms = start.elapsed().as_millis();
    let after_conversion = Sample::capture();
    let start = Instant::now();
    let mut v = match Vault::unlock(&path, PASSPHRASE) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let password_ms = start.elapsed().as_millis();
    let key = match Key::random() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match v.remember(&key) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let start = Instant::now();
    let shared = match fixtures::schedules(&mut v, scale.reminders) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let prepare_ms = start.elapsed().as_millis();
    let query = Query::today(DATE, ZONE.into());
    let initial = match v.page(&query, now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if initial.pending < i64::from(scale.events) || initial.items.is_empty() {
        return Err(anyhow::anyhow!("missing test backlog or schedule"));
    }
    let queued = initial.pending;
    let archives = match v.archives() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if archives.len() != 50 {
        return Err(anyhow::anyhow!("missing archive"));
    }
    drop(archives);
    drop(initial);
    drop(v);
    let mut opens = Vec::new();
    for _ in 0..scale.opens {
        let timer = Instant::now();
        let active = match Vault::trusted(&path, &key) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match active.page(&query, now) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        opens.push(timer.elapsed().as_micros() as u64);
    }
    let mut v = match Vault::trusted(&path, &key) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(key);
    match fs::remove_file(with_suffix(&path, ".trusted")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let before = Sample::capture();
    let timings = match views(&mut v, query, scale.samples, scale.interactions, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let returned = Sample::capture();
    let writes = match edits(&mut v, shared, scale.interactions, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let after = Sample::capture();
    // Observe the file length before close checkpoints and removes the WAL.
    let wal = match fs::metadata(with_suffix(&path, "-wal")) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let query = Query::today(DATE, ZONE.into());
    let mut tail = Vec::with_capacity(usize::from(scale.samples));
    for _ in 0..scale.samples {
        let timer = Instant::now();
        match v.page(&query, now) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        tail.push(timer.elapsed().as_micros() as u64);
    }
    let closing = Instant::now();
    drop(v);
    let close_us = closing.elapsed().as_micros();
    let db = match fs::metadata(&path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match crate::privacy::inspect(&path) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let kept = if scale.keep { Some(dir.keep()) } else { None };
    let report = serde_json::json!({
        "arch":std::env::consts::ARCH,"os":std::env::consts::OS,"debug_assertions":cfg!(debug_assertions),
        "events":scale.events,"encrypted_bytes":db.len(),"archives":50,"rules":1000,"reminders":scale.reminders,
        "queued":queued,"legacy_ms":legacy_ms,"migration_ms":migration_ms,"portable_password_ms":password_ms,
        "schedules_and_queue_ms":prepare_ms,"trusted_reopen_and_today_us":Distribution::report(opens),
        "reads_us":timings,"durable_edits_us":writes,"baseline":baseline,"after_conversion":after_conversion,
        "wal_bytes_before_close":wal.len(),"close_us":close_us,"today_after_edits_us":Distribution::report(tail),
        "before_reads":before,"after_reads":returned,"after_edits":after,"retained_directory":kept
    });
    println!("{report}");
    Ok(())
}

/// The optional history uses the same distribution as a paired browser import.
#[derive(clap::Args)]
pub struct Demo {
    parent: PathBuf,
    #[arg(long, value_parser=clap::value_parser!(u32).range(1..=20000))]
    archive_rows: Option<u32>,
}

/// A native window fixture never enables alarms or remote work.
pub fn demo(options: Demo) -> Result<()> {
    let dir = match crate::isolated::workspace()
        .prefix("sillok-view-")
        .tempdir_in(&options.parent)
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = dir.path().join("tasks.db");
    let zone = jiff::tz::TimeZone::system();
    let name = match zone.iana_name() {
        Some(name) => name,
        None => "UTC",
    };
    match populate(&path, name, options.archive_rows) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    println!("{}", dir.keep().display());
    Ok(())
}

/// The accessibility fixture pins the civil day to the same zone as its child processes.
pub(super) fn populate(path: &Path, name: &str, rows: Option<u32>) -> Result<()> {
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match migration::enroll(path, PASSPHRASE, &kit, false, Cost::PORTABLE) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let mut vault = match Vault::unlock(path, PASSPHRASE) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match sillok::vault::synthetic::populate(&mut vault, name, Timestamp::now()) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    if let Some(count) = rows {
        match fixtures::archive(&mut vault, count) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    drop(vault);
    Ok(())
}
