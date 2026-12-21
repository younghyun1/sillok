//! Serialize read projections in place. The helper only needs to return the requested presentation.
use super::{
    outcome::{Mode, Outcome},
    render,
};
use crate::{
    domain::{event::context::WorkContext, record::Record},
    error::SillokError,
};
use serde::{Serialize, Serializer};
use serde_json::Value;

/// The compact shape carries warnings at the top level only when present.
#[derive(Serialize)]
struct Compact<'a, T> {
    #[serde(flatten)]
    data: &'a T,
    warnings: &'a [String],
}

/// Flat reads retain the records field and optionally include a page cursor.
#[derive(Serialize)]
pub(crate) struct Rows<'a> {
    pub records: List<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<&'a Page>,
}

/// Continuation metadata appears only on explicitly paged reads.
#[derive(Serialize)]
pub(crate) struct Page {
    pub size: usize,
    pub next_cursor: Option<String>,
}

impl Page {
    /// The same filters can be reused without retyping the sort key.
    pub fn footer(&self, mut out: String) -> String {
        if let Some(cursor) = &self.next_cursor {
            out.push_str(&format!(
                "\nNext page with --page-size {} --cursor {cursor}",
                self.size
            ));
        }
        out
    }
}

/// A flat query result and the caller's context preference.
pub(crate) struct List<'a>(pub &'a [Record], pub bool);

/// Reuse the record schema. Never leak work context on a compact read without --full.
#[derive(Serialize)]
pub(super) struct Row<'a> {
    #[serde(flatten)]
    pub(super) record: &'a Record,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) context: Option<&'a WorkContext>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    pub(super) activity: &'a [&'static str],
}

impl Serialize for List<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|record| Row {
            record,
            context: self.1.then_some(&record.context),
            activity: &[],
        }))
    }
}

/// Delay human formatting until requested. Machine reads encode the final document exactly once.
pub(crate) fn result(
    command: &'static str,
    mode: Mode,
    warnings: Vec<String>,
    value: &impl Serialize,
    human: impl FnOnce() -> String,
) -> Result<Outcome, SillokError> {
    let text = match mode {
        Mode::Human => {
            return Ok(Outcome::read(command, Value::Null)
                .with_human(human())
                .with_warnings(warnings));
        }
        Mode::Json => match render::envelope(command, value, &warnings) {
            Ok(text) => text,
            Err(error) => return Err(error),
        },
        Mode::Compact => {
            let encoded = if warnings.is_empty() {
                serde_json::to_string(value)
            } else {
                serde_json::to_string(&Compact {
                    data: value,
                    warnings: &warnings,
                })
            };
            match encoded {
                Ok(text) => text,
                Err(error) => return Err(error.into()),
            }
        }
    };
    Ok(Outcome::serialized(command, text))
}

#[cfg(test)]
mod tests {
    use super::{List, Mode, Rows, SillokError, result};
    use crate::cli::output::outcome::Shape;
    use serde_json::{Value, json};
    use std::cell::Cell;

    #[test]
    fn warnings_follow_output_mode_and_human_text_is_lazy() -> Result<(), SillokError> {
        let calls = Cell::new(0);
        let payload = Rows {
            records: List(&[], false),
            page: None,
        };
        for mode in [Mode::Compact, Mode::Json, Mode::Human] {
            let outcome = match result("query", mode, vec!["timezone".into()], &payload, || {
                calls.set(calls.get() + 1);
                "Readable".to_string()
            }) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if mode == Mode::Human {
                assert_eq!(outcome.human.as_deref(), Some("Readable"));
                assert_eq!(outcome.warnings, ["timezone"]);
                assert!(outcome.data.is_null());
                continue;
            }
            assert!(outcome.human.is_none());
            assert!(outcome.warnings.is_empty());
            let raw = match outcome.shape {
                Shape::Serialized(text) => text,
                _ => return Err(SillokError::Usage("missing serialized result".into())),
            };
            let value = match serde_json::from_str::<Value>(&raw) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            assert_eq!(value["warnings"], json!(["timezone"]));
            if mode == Mode::Json {
                assert_eq!(value["data"], json!({"records":[]}));
                assert_eq!(value["command"], "query");
                assert!(value["generated_at"].is_string());
            } else {
                assert_eq!(value, json!({"records":[],"warnings":["timezone"]}));
            }
            assert_eq!(calls.get(), 0);
        }
        assert_eq!(calls.get(), 1);
        Ok(())
    }
}
