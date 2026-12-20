//! Readable text for records, trees, and lists.

use crate::domain::event::envelope::Event;
use crate::domain::record::Record;
use crate::domain::tree::TreeNode;
use crate::domain::zone::Zone;
use std::fmt::Write;

/// One-line summary: `[status kind] text  (id, local time)`.
pub fn line(record: &Record, zone: &Zone) -> String {
    let mut out = String::with_capacity(record.text.len() + 88);
    push_line(&mut out, record, zone);
    out
}

/// Append directly to the list or tree buffer so a long day allocates no temporary lines.
fn push_line(out: &mut String, record: &Record, zone: &Zone) {
    match write!(
        out,
        "[{} {}] {}  ({}, {})",
        record.status.as_str(),
        record.kind.as_str(),
        record.text,
        record.id,
        zone.format_human(record.created_at)
    ) {
        Ok(_) => {}
        Err(error) => tracing::warn!(error=%error,"Cannot format record summary"),
    }
    if !record.tags.is_empty() {
        out.push(' ');
        for tag in &record.tags {
            out.push_str(" #");
            out.push_str(tag);
        }
    }
}

/// Indented forest; activity follows each touched record.
pub fn forest(title: &str, nodes: &[TreeNode<'_>], zone: &Zone) -> String {
    let mut out = format!("{title}\n");
    if nodes.is_empty() {
        out.push_str("No records.");
        return out;
    }
    for node in nodes {
        push_node(&mut out, node, zone);
    }
    trim(out)
}

/// Flat list with a count header.
pub fn list(title: &str, records: &[Record], zone: &Zone) -> String {
    let mut out = format!("{title} ({})\n", records.len());
    for record in records {
        out.push_str("- ");
        push_line(&mut out, record, zone);
        out.push('\n');
    }
    trim(out)
}

/// Record details and history.
pub fn show(record: &Record, events: &[Event], zone: &Zone) -> String {
    let mut out = line(record, zone);
    out.push('\n');
    if let Some(parent) = record.parent {
        out.push_str(&format!("parent: {parent}"));
        out.push('\n');
    }
    if let Some(purpose) = &record.purpose {
        out.push_str(&format!("purpose: {purpose}"));
        out.push('\n');
    }
    if let Some(note) = &record.note {
        out.push_str(&format!("note: {note}"));
        out.push('\n');
    }
    if let Some(reason) = &record.retraction_reason {
        out.push_str(&format!("retracted: {reason}"));
        out.push('\n');
    }
    out.push_str(&format!(
        "updated: {}",
        zone.format_human(record.updated_at)
    ));
    out.push('\n');
    out.push_str("history:\n");
    for event in events {
        out.push_str(&format!(
            "- {} {} by {}",
            zone.format_human(event.body.event_at),
            event.body.kind.activity(),
            event.body.actor
        ));
        out.push('\n');
    }
    trim(out)
}

/// Bound indentation for deep imports. Include the exact level even past the terminal width.
fn push_node(out: &mut String, node: &TreeNode<'_>, zone: &Zone) {
    for _ in 0..node.depth.min(32) {
        out.push_str("  ");
    }
    if node.depth > 32 {
        out.push_str("[depth ");
        out.push_str(&node.depth.to_string());
        out.push_str("] ");
    }
    out.push_str("- ");
    push_line(out, node.record, zone);
    if let Some((first, rest)) = node.activity.split_first() {
        out.push_str("  <");
        out.push_str(first);
        for label in rest {
            out.push_str(", ");
            out.push_str(label);
        }
        out.push('>');
    }
    out.push('\n');
}

fn trim(mut value: String) -> String {
    while value.ends_with('\n') {
        value.pop();
    }
    value
}
