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
    private_clean_kib: Option<u64>,
    private_dirty_kib: Option<u64>,
    anonymous_kib: Option<u64>,
    anon_huge_kib: Option<u64>,
    rss_kib: Option<u64>,
    swap_kib: Option<u64>,
    swap_pss_kib: Option<u64>,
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
        let mem = memory(path);
        let (voluntary_switches, involuntary_switches) = match context(path) {
            Some((v, i)) => (Some(v), Some(i)),
            None => (None, None),
        };
        Self {
            worker_unparks,
            private_kib: mem.map(|m| m.clean + m.dirty),
            private_clean_kib: mem.map(|m| m.clean),
            private_dirty_kib: mem.map(|m| m.dirty),
            anonymous_kib: mem.and_then(|m| m.anon),
            anon_huge_kib: mem.and_then(|m| m.huge),
            rss_kib: mem.map(|m| m.rss),
            swap_kib: mem.and_then(|m| m.swap),
            swap_pss_kib: mem.and_then(|m| m.swap_pss),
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

/// File-backed code is reclaimable. Anonymous allocations and huge pages
/// explain why two runs of the same executable can have different residency.
#[derive(Copy, Clone)]
struct Memory {
    rss: u64,
    clean: u64,
    dirty: u64,
    anon: Option<u64>,
    huge: Option<u64>,
    swap: Option<u64>,
    swap_pss: Option<u64>,
}

fn memory(path: &Path) -> Option<Memory> {
    let raw = match fs::read_to_string(path.join("smaps_rollup")) {
        Ok(v) => v,
        Err(_) => return None,
    };
    counters(&raw)
}

/// Keep swapped pages distinct from the resident working set, especially after long idle periods.
fn counters(raw: &str) -> Option<Memory> {
    match (
        value(raw, "Rss:"),
        value(raw, "Private_Clean:"),
        value(raw, "Private_Dirty:"),
    ) {
        (Some(rss), Some(clean), Some(dirty)) => Some(Memory {
            rss,
            clean,
            dirty,
            anon: value(raw, "Anonymous:"),
            huge: value(raw, "AnonHugePages:"),
            swap: value(raw, "Swap:"),
            swap_pss: value(raw, "SwapPss:"),
        }),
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

/// A missing proportional swap counter differs from a supported counter showing zero.
#[test]
fn distinguish_swapped_pages_from_freed_memory() {
    let base = "Rss: 64 kB\nPrivate_Clean: 4 kB\nPrivate_Dirty: 12 kB\nSwap: 36 kB\n";
    assert!(matches!(
        counters(base),
        Some(Memory {
            rss: 64,
            swap: Some(36),
            swap_pss: None,
            ..
        })
    ));
    let none = format!("{base}SwapPss: 0 kB\n");
    assert!(matches!(
        counters(&none),
        Some(Memory {
            swap_pss: Some(0),
            ..
        })
    ));
}
