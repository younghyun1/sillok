//! Cursor stability and the single Work body across CLI creation, replay and editing.
mod support;
use serde_json::{Value, json};
use support::{Sandbox, TestResult, fail, run_input, strings};

/// Page markers are intentionally opaque to scripts.
fn cursor(page: &Value) -> Result<&str, Box<dyn std::error::Error>> {
    match page.pointer("/page/next_cursor").and_then(Value::as_str) {
        Some(value) => Ok(value),
        None => Err(fail("expected another page")),
    }
}

#[test]
fn pages_break_equal_time_ties_reject_filter_changes_and_ignore_later_insertions() -> TestResult {
    let home = match Sandbox::new() {
        Ok(root) => root,
        Err(e) => return Err(e),
    };
    for title in ["one", "two", "three", "four", "five"] {
        match home.ok(&[
            "--at",
            "2026-12-01T09:00:00Z",
            "objective",
            "add",
            title,
            "--body",
            "Part A\nPart B",
        ]) {
            Ok(_) => {}
            Err(e) => return Err(e),
        }
    }
    let all = match home.json(&["query"]) {
        Ok(v) => v,
        Err(e) => return Err(e),
    };
    assert!(all.get("page").is_none());
    let expected = strings(&all, "/records", "/id");
    assert_eq!(expected.len(), 5);
    let first = match home.json(&["query", "--body", "part b", "--page-size", "2"]) {
        Ok(v) => v,
        Err(e) => return Err(e),
    };
    assert_eq!(first["page"]["size"], 2);
    assert_eq!(strings(&first, "/records", "/id"), expected[3..]);
    let key = match cursor(&first) {
        Ok(k) => k,
        Err(e) => return Err(e),
    };
    match home.ok(&[
        "--at",
        "2026-12-02T00:00:00Z",
        "note",
        "newer",
        "--body",
        "part b",
    ]) {
        Ok(_) => {}
        Err(e) => return Err(e),
    }
    for args in [
        vec!["query", "--page-size", "2", "--cursor", key],
        vec!["objective", "list", "--page-size", "2", "--cursor", key],
        vec![
            "query",
            "--body",
            "part b",
            "--page-size",
            "2",
            "--cursor",
            "invalid",
        ],
    ] {
        let (_, err) = match home.error(&args) {
            Ok(v) => v,
            Err(e) => return Err(e),
        };
        assert!(err.to_string().contains("invalid_cursor"));
    }
    let last = match home.json(&[
        "--json",
        "query",
        "--body",
        "part b",
        "--page-size",
        "3",
        "--cursor",
        key,
    ]) {
        Ok(v) => v,
        Err(e) => return Err(e),
    };
    assert_eq!(last["data"]["page"], json!({"size":3,"next_cursor":null}));
    assert_eq!(strings(&last, "/data/records", "/id"), expected[..3]);
    let objectives = match home.json(&["objective", "list", "--page-size", "2"]) {
        Ok(v) => v,
        Err(e) => return Err(e),
    };
    assert_eq!(strings(&objectives, "/records", "/id"), expected[3..]);
    let human = match home.ok(&["--human", "objective", "list", "--page-size", "2"]) {
        Ok(v) => v,
        Err(e) => return Err(e),
    };
    assert!(human.contains("--page-size 2 --cursor "));
    for flags in [
        vec!["day", "--page-size", "0"],
        vec!["query", "--page-size", "129"],
        vec!["query", "--limit", "2", "--page-size", "2"],
        vec!["day", "--cursor", key],
    ] {
        match home.run(&flags) {
            Ok(reply) => assert!(!reply.status.success()),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[test]
fn day_pages_keep_ancestors_and_count_each_touched_record_once() -> TestResult {
    let home = match Sandbox::new() {
        Ok(root) => root,
        Err(e) => return Err(e),
    };
    let parent = match home.ok(&["--at", "2026-03-06T12:00:00Z", "objective", "add", "Garden"]) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };
    let earlier = match home.ok(&[
        "--at",
        "2026-03-08T08:19:00Z",
        "note",
        "Sow",
        "--parent",
        &parent,
    ]) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };
    let later = match home.ok(&[
        "--at",
        "2026-03-09T05:59:00Z",
        "note",
        "Water",
        "--parent",
        &parent,
        "--body",
        "A\nB",
    ]) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };
    let mut args = vec![
        "--tz",
        "America/Denver",
        "day",
        "--date",
        "2026-03-08",
        "--page-size",
        "1",
    ];
    let first = match home.json(&args) {
        Ok(page) => page,
        Err(e) => return Err(e),
    };
    assert_eq!(first["date"], "2026-03-08");
    assert_eq!(first["records"][0]["id"], parent);
    assert!(first["records"][0].get("activity").is_none());
    assert_eq!(strings(&first, "/records/0/children", "/id"), [later]);
    assert_eq!(
        first["records"][0]["children"][0]["activity"],
        json!(["recorded", "amended"])
    );
    let key = match cursor(&first) {
        Ok(k) => k,
        Err(e) => return Err(e),
    };
    args.extend(["--cursor", key]);
    let last = match home.json(&args) {
        Ok(page) => page,
        Err(e) => return Err(e),
    };
    assert_eq!(last["records"][0]["id"], parent);
    assert_eq!(strings(&last, "/records/0/children", "/id"), [earlier]);
    assert_eq!(last["page"]["next_cursor"], Value::Null);
    Ok(())
}

#[test]
fn multiline_body_reuses_note_and_survives_completion_and_replay() -> TestResult {
    let home = match Sandbox::new() {
        Ok(root) => root,
        Err(e) => return Err(e),
    };
    let body = "Walk the dog\n\n실록 🐕";
    let id = match home.ok(&["objective", "add", "Weekend", "--body", body]) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };
    match home.ok(&["objective", "complete", &id]) {
        Ok(_) => {}
        Err(e) => return Err(e),
    }
    for (args, expected) in [
        (vec!["show", &id], Some(body)),
        (vec!["amend", &id, "--note", "A\nB"], Some("A\nB")),
        (
            vec!["amend", &id, "--body", "Edited\nbody"],
            Some("Edited\nbody"),
        ),
        (vec!["amend", &id, "--clear-body"], None),
    ] {
        match home.ok(&args) {
            Ok(_) => {}
            Err(e) => return Err(e),
        }
        let shown = match home.json(&["show", &id]) {
            Ok(v) => v,
            Err(e) => return Err(e),
        };
        assert_eq!(shown["record"]["text"], "Weekend");
        assert_eq!(shown["record"]["note"].as_str(), expected);
        assert!(shown["record"].get("body").is_none());
    }
    let batch = |input: &str| {
        run_input(
            &home.store,
            home.dir.path(),
            &["--json", "note", "--stdin", "--body", "Default"],
            &[],
            Some(input),
        )
    };
    let output = match batch("{\"text\":\"A\",\"body\":\"one\\ntwo\"}\n{\"text\":\"B\"}") {
        Ok(v) => v,
        Err(e) => return Err(e),
    };
    assert!(output.status.success());
    let view: Value = match serde_json::from_slice(&output.stdout) {
        Ok(v) => v,
        Err(e) => return Err(e.into()),
    };
    assert_eq!(view["data"]["ids"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        strings(&view, "/data/records", "/note"),
        ["one\ntwo", "Default"]
    );
    let invalid = format!(
        "{{\"text\":\"C\"}}\n{{\"text\":\"D\",\"body\":\"{}\"}}",
        "💬".repeat(2049)
    );
    match batch(&invalid) {
        Ok(v) => assert!(!v.status.success()),
        Err(e) => return Err(e),
    }
    let records = match home.json(&["query"]) {
        Ok(v) => v,
        Err(e) => return Err(e),
    };
    assert_eq!(strings(&records, "/records", "/id").len(), 3);
    match home.ok(&["doctor"]) {
        Ok(_) => Ok(()),
        Err(e) => Err(e),
    }
}
