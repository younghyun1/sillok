//! One-pass JSON for arbitrary-depth Work hierarchies. Serde encodes all values and escaping.
//! Only fixed structural delimiters are written here, so encoding needs no recursive serializer.
use super::{
    outcome::{Mode, Outcome},
    render::Header,
    rows::Row,
};
use crate::{domain::tree::TreeNode, error::SillokError};
use jiff::civil::Date;
use serde::Serialize;

/// Add civil metadata only for a day query.
#[derive(Serialize)]
pub(crate) struct Day<'a> {
    pub date: Date,
    pub tz: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<&'a super::rows::Page>,
}

/// Write object fields, leaving space for one final member. A schema change to a scalar fails closed.
fn open(out: &mut Vec<u8>, object: &impl Serialize) -> Result<(), SillokError> {
    match serde_json::to_writer(&mut *out, object) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    if out.pop() != Some(b'}') {
        return Err(SillokError::datashape(
            "invalid_datashape",
            "expected a Work object",
        ));
    }
    Ok(())
}

/// Emit one row at a time. Keep the parent's object open while writing the children array.
fn write_rows(out: &mut Vec<u8>, rows: &[TreeNode<'_>], full: bool) -> Result<(), SillokError> {
    out.extend_from_slice(br#""records":["#);
    let mut depth = 0usize;
    let mut first = true;
    for node in rows {
        if node.depth > depth {
            if first || node.depth != depth + 1 {
                return Err(SillokError::datashape(
                    "invalid_datashape",
                    "missing Work parent",
                ));
            }
            out.extend_from_slice(br#","children":["#);
        } else if !first {
            out.push(b'}');
            for _ in node.depth..depth {
                out.extend_from_slice(b"]}");
            }
            out.push(b',');
        }
        let row = Row {
            record: node.record,
            context: full.then_some(&node.record.context),
            activity: &node.activity,
        };
        match open(out, &row) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        first = false;
        depth = node.depth;
    }
    if !first {
        out.push(b'}');
        for _ in 0..depth {
            out.extend_from_slice(b"]}");
        }
    }
    out.push(b']');
    Ok(())
}

/// Keep both wire shapes and the lazy human renderer. Release the projection after this call.
pub(crate) fn result(
    mode: Mode,
    warnings: Vec<String>,
    rows: &[TreeNode<'_>],
    full: bool,
    day: Option<Day<'_>>,
    human: impl FnOnce() -> String,
) -> Result<Outcome, SillokError> {
    let command = if day.is_some() { "day" } else { "tree" };
    if mode == Mode::Human {
        return Ok(Outcome::read(command, serde_json::Value::Null)
            .with_human(human())
            .with_warnings(warnings));
    }
    let mut out = Vec::with_capacity(rows.len().saturating_mul(256).min(1024 * 1024));
    if mode == Mode::Json {
        match open(&mut out, &Header::new(command)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        out.extend_from_slice(br#","data":"#);
    }
    match day {
        Some(head) => {
            match open(&mut out, &head) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            out.push(b',');
        }
        None => out.push(b'{'),
    }
    match write_rows(&mut out, rows, full) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    if mode == Mode::Json {
        out.push(b'}');
    }
    if mode == Mode::Json || !warnings.is_empty() {
        out.extend_from_slice(br#","warnings":"#);
        match serde_json::to_writer(&mut out, &warnings) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    out.push(b'}');
    let text = match String::from_utf8(out) {
        Ok(text) => text,
        Err(_) => {
            return Err(SillokError::datashape(
                "invalid_datashape",
                "invalid UTF-8 in Work output",
            ));
        }
    };
    Ok(Outcome::serialized(command, text))
}
