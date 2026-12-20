//! Linux process counters. Voluntary switches approximate wakeups and are labeled as such.

use serde::Serialize;
use std::{
    fs,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

static UNPARKS: AtomicU64 = AtomicU64::new(0);

/// Count actual Tokio worker resumes. This deliberately excludes kernel and other process activity.
pub(crate) fn unpark() {
    UNPARKS.fetch_add(1, Ordering::Relaxed);
}

#[derive(Serialize)]
pub struct Sample {
    worker_unparks: Option<u64>,
    private_kib: Option<u64>,
    rss_kib: Option<u64>,
    voluntary_switches: Option<u64>,
    involuntary_switches: Option<u64>,
    user_system_ticks: Option<u64>,
    discharging_uwh: Option<u64>,
}

impl Sample {
    /// Never substitute zero for unavailable counters, charging systems or desktop hosts.
    pub fn capture() -> Self {
        Self::at(
            Path::new("/proc/self"),
            Some(UNPARKS.load(Ordering::Relaxed)),
        )
    }

    /// Keep external processes separate. A parent runtime cannot observe a child's unpark events.
    pub fn child(pid: u32) -> Self {
        Self::at(Path::new(&format!("/proc/{pid}")), None)
    }

    fn at(path: &Path, worker_unparks: Option<u64>) -> Self {
        let (rss_kib, private_kib) = match memory(path) {
            Some((r, p)) => (Some(r), Some(p)),
            None => (None, None),
        };
        let (voluntary_switches, involuntary_switches) = match context(path) {
            Some((v, i)) => (Some(v), Some(i)),
            None => (None, None),
        };
        Self {
            worker_unparks,
            private_kib,
            rss_kib,
            voluntary_switches,
            involuntary_switches,
            user_system_ticks: cpu(path),
            discharging_uwh: battery(),
        }
    }
}

fn value(text: &str, label: &str) -> Option<u64> {
    text.lines()
        .find_map(|line| line.strip_prefix(label))
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| match s.parse() {
            Ok(v) => Some(v),
            Err(_) => None,
        })
}

fn memory(path: &Path) -> Option<(u64, u64)> {
    let raw = match fs::read_to_string(path.join("smaps_rollup")) {
        Ok(v) => v,
        Err(_) => return None,
    };
    match (
        value(&raw, "Rss:"),
        value(&raw, "Private_Clean:"),
        value(&raw, "Private_Dirty:"),
    ) {
        (Some(r), Some(a), Some(b)) => Some((r, a + b)),
        _ => None,
    }
}

fn cpu(path: &Path) -> Option<u64> {
    let raw = match fs::read_to_string(path.join("stat")) {
        Ok(v) => v,
        Err(_) => return None,
    };
    let (_, rest) = match raw.rsplit_once(')') {
        Some(v) => v,
        None => return None,
    };
    let mut fields = rest.split_whitespace().skip(11);
    let mut ticks = 0;
    for _ in 0..2 {
        let field = match fields.next() {
            Some(v) => v,
            None => return None,
        };
        ticks += match field.parse::<u64>() {
            Ok(v) => v,
            Err(_) => return None,
        };
    }
    Some(ticks)
}

/// Context-switch counters are thread-specific. Capture every runtime thread.
fn context(path: &Path) -> Option<(u64, u64)> {
    let list = match fs::read_dir(path.join("task")) {
        Ok(v) => v,
        Err(_) => return None,
    };
    let (mut v, mut i) = (0, 0);
    for task in list {
        let path = match task {
            Ok(e) => e.path(),
            Err(_) => return None,
        };
        let raw = match fs::read_to_string(path.join("status")) {
            Ok(v) => v,
            Err(_) => return None,
        };
        match (
            value(&raw, "voluntary_ctxt_switches:"),
            value(&raw, "nonvoluntary_ctxt_switches:"),
        ) {
            (Some(a), Some(b)) => {
                v += a;
                i += b;
            }
            _ => return None,
        }
    }
    Some((v, i))
}

/// A whole-system battery counter is contextual only, never an isolated per-app energy result.
fn battery() -> Option<u64> {
    let list = match fs::read_dir(Path::new("/sys/class/power_supply")) {
        Ok(v) => v,
        Err(_) => return None,
    };
    let mut total = 0;
    for supply in list {
        let path = match supply {
            Ok(entry) => entry.path(),
            Err(_) => return None,
        };
        if matches!(fs::read_to_string(path.join("type")),Ok(kind) if kind.trim()=="Battery") {
            let Ok(status) = fs::read_to_string(path.join("status")) else {
                return None;
            };
            if status.trim() != "Discharging" {
                return None;
            }
            let Ok(value) = fs::read_to_string(path.join("energy_now")) else {
                return None;
            };
            total += match value.trim().parse::<u64>() {
                Ok(n) => n,
                Err(_) => return None,
            };
        }
    }
    (total > 0).then_some(total)
}
