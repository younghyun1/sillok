//! Golden output from the last published CLI, including its uncheckpointed WAL.

mod support;

use std::path::Path;
use support::{Sandbox, TestResult, run_with};

/// Only disposable copies may be opened. SQLite can consume a WAL on close.
#[test]
fn previous_release_outputs_survive_reopen() -> TestResult {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1_2_0");
    let sandbox = match Sandbox::new() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for (name, target) in [
        ("store.db", sandbox.store.as_path()),
        ("store.db-wal", &sandbox.path("sillok.db-wal")),
    ] {
        match std::fs::copy(dir.join(name), target) {
            Ok(_) => {}
            Err(error) => return Err(Box::new(error)),
        }
    }
    let probes: &[(&str, &[&str])] = &[
        ("events.jsonl", &["export", "--events"]),
        ("day.json", &["day", "--date", "2026-03-08"]),
        ("day.human", &["--human", "day", "--date", "2026-03-08"]),
        (
            "query.json",
            &[
                "--full",
                "query",
                "--from",
                "2026-03-07",
                "--to",
                "2026-03-09",
            ],
        ),
        (
            "tree.json",
            &["tree", "01a291d0-8d58-7554-a784-d233b3ce8b21"],
        ),
        ("events.jsonl", &["export", "--events"]),
    ];
    for (name, args) in probes {
        let expected = match std::fs::read(dir.join(name)) {
            Ok(bytes) => bytes,
            Err(error) => return Err(Box::new(error)),
        };
        let output = match run_with(
            &sandbox.store,
            sandbox.dir.path(),
            args,
            &[("SILLOK_TZ", "America/Denver")],
        ) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(output.status.success(), "{name}");
        assert_eq!(output.stdout, expected, "{name}");
    }
    Ok(())
}
