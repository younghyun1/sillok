//! Fixture coverage of structural delimiters, context disclosure, ordering and stack safety.
use super::{
    forest::{Day, result},
    outcome::{Mode, Shape},
};
use crate::{
    cli::human::records as human,
    domain::{
        event::context::WorkContext,
        id::RecordId,
        record::{Record, RecordKind, RecordStatus},
        time::Timestamp,
        tree::build_forest,
        zone::Zone,
    },
    error::SillokError,
};
use serde_json::{Value, json};
use std::collections::HashMap;

/// Hold creation time fixed so every sibling comparison has to use the ID.
fn row(id: RecordId, parent: Option<RecordId>) -> Record {
    Record {
        id,
        parent,
        kind: RecordKind::Task,
        status: RecordStatus::Open,
        text: String::from("work \" ] },\n한글"),
        purpose: None,
        note: None,
        tags: Vec::new(),
        retraction_reason: None,
        prior_status: None,
        created_at: Timestamp::from_millis(1234),
        updated_at: Timestamp::from_millis(1234),
        context: WorkContext {
            cwd: Some("/private/project".into()),
            ..Default::default()
        },
    }
}

#[test]
fn close_branches_and_preserve_activity_context_and_warnings() -> Result<(), SillokError> {
    let mut ids = std::array::from_fn(|_| RecordId::new_v7());
    ids.sort_unstable();
    let [a, b, c, d, e, f] = ids;
    let records = [
        row(f, Some(RecordId::new_v7())),
        row(e, Some(a)),
        row(c, Some(b)),
        row(b, Some(a)),
        row(d, Some(c)),
        row(a, None),
    ];
    let nodes = match build_forest(&records, HashMap::from([(b, vec!["recorded", "moved"])])) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(
        nodes
            .iter()
            .map(|n| (n.record.id, n.depth))
            .collect::<Vec<_>>(),
        [(a, 0), (b, 1), (c, 2), (d, 3), (e, 1), (f, 0)]
    );
    for mode in [Mode::Json, Mode::Compact] {
        for full in [false, true] {
            let date = jiff::civil::date(2026, 12, 20);
            let day = Some(Day {
                date,
                tz: "America/Denver",
                page: None,
            });
            let outcome = match result(
                mode,
                vec!["warn\"\n".into()],
                &nodes,
                full,
                day,
                String::new,
            ) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let Shape::Serialized(text) = outcome.shape else {
                return Err(SillokError::Usage("missing machine output".into()));
            };
            let doc = match serde_json::from_str::<Value>(&text) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            assert_eq!(doc["warnings"], json!(["warn\"\n"]));
            let body = if mode == Mode::Json {
                assert_eq!(doc["ok"], true);
                assert_eq!(doc["command"], "day");
                assert!(doc["generated_at"].is_string());
                assert!(doc["data"].get("warnings").is_none());
                &doc["data"]
            } else {
                &doc
            };
            assert_eq!(body["date"], "2026-12-20");
            assert_eq!(body["tz"], "America/Denver");
            let root = &body["records"][0];
            assert!(root.get("activity").is_none());
            let first = &root["children"][0];
            assert_eq!(first["activity"], json!(["recorded", "moved"]));
            assert_eq!(first["children"][0]["children"][0]["id"], json!(d));
            assert_eq!(root["children"][1]["id"], json!(e));
            assert_eq!(body["records"][1]["id"], json!(f));
            assert_eq!(body["records"][1]["text"], records[0].text);
            assert!(!text.contains("\"children\":[]"));
            assert_eq!(
                text.matches("/private/project").count(),
                if full { 6 } else { 0 }
            );
        }
    }
    Ok(())
}

#[test]
fn corrupt_hierarchies_never_silently_lose_work() -> Result<(), SillokError> {
    let a = RecordId::new_v7();
    let b = RecordId::new_v7();
    for records in [
        [row(a, None), row(b, Some(b))],
        [row(a, Some(b)), row(b, Some(a))],
        [row(a, None), row(a, None)],
    ] {
        assert!(build_forest(&records, HashMap::new()).is_err());
    }
    let empty = match result(Mode::Compact, Vec::new(), &[], false, None, String::new) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(matches!(empty.shape,Shape::Serialized(text) if text==r#"{"records":[]}"#));
    Ok(())
}

#[test]
fn ten_thousand_levels_without_recursive_build_encoding_or_drop() -> Result<(), SillokError> {
    let mut parent = None;
    let records: Vec<_> = (0..10_000)
        .map(|_| {
            let id = RecordId::new_v7();
            row(id, parent.replace(id))
        })
        .collect();
    let nodes = match build_forest(&records, HashMap::new()) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(nodes.len(), records.len());
    let outcome = match result(Mode::Json, Vec::new(), &nodes, false, None, String::new) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Shape::Serialized(text) = outcome.shape else {
        return Err(SillokError::Usage("missing nested result".into()));
    };
    assert_eq!(text.matches("\"children\":[").count(), 9999);
    assert_eq!(text.matches("\"id\":").count(), 10_000);
    // IgnoredAny scans the entire JSON document without constructing another recursive tree.
    match serde_json::from_str::<serde::de::IgnoredAny>(&text) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let readable = human::forest("Imported", &nodes, &Zone::utc());
    assert!(readable.contains("[depth 9999] "));
    assert!(readable.len() < 2_000_000);
    Ok(())
}
