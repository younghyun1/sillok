//! Match compact, full and readable views for the same ordered projection.
mod support;

use serde_json::json;
use support::{Sandbox, TestResult};

#[test]
fn nested_context_is_opt_in_and_preserves_order() -> TestResult {
    let sandbox = match Sandbox::new() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let root = match sandbox.ok(&[
        "--at",
        "2026-04-06T08:00:00Z",
        "objective",
        "add",
        "Morning",
    ]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let first = match sandbox.ok(&[
        "--at",
        "2026-04-06T09:00:00Z",
        "note",
        "Read \"book\"",
        "--tags",
        "one,two",
        "--parent",
        &root,
    ]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let second = match sandbox.ok(&[
        "--at",
        "2026-04-06T11:00:00Z",
        "note",
        "Refill",
        "--parent",
        &root,
    ]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let compact = match sandbox.json(&["day", "--date", "2026-04-06"]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let full = match sandbox.json(&["--full", "--json", "day", "--date", "2026-04-06"]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let human = match sandbox.ok(&["--human", "day", "--date", "2026-04-06"]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(full["warnings"], json!([]));
    assert_eq!(full["data"]["records"][0]["id"], root);
    let rows = &full["data"]["records"][0]["children"];
    assert_eq!(rows[0]["id"], first);
    assert_eq!(rows[1]["id"], second);
    assert!(rows[0]["context"]["cwd"].is_string());
    assert_eq!(rows[0]["activity"], json!(["recorded"]));
    assert!(rows[0].get("children").is_none());
    assert!(compact["records"][0].get("context").is_none());
    assert!(
        compact["records"][0]["children"][0]
            .get("context")
            .is_none()
    );
    assert_eq!(
        compact["records"][0]["children"][0]["text"],
        "Read \"book\""
    );
    assert!(human.contains("  #one #two  <recorded>"));
    assert!(!human.contains("context"));
    Ok(())
}
