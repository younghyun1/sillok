//! Serialize read projections in place. The helper only needs to return the requested presentation.
use super::{
    outcome::{Mode, Outcome},
    render,
};
use crate::{
    domain::{event::context::WorkContext, record::Record, tree::TreeNode},
    error::SillokError,
};
use jiff::civil::Date;
use serde::{Serialize, Serializer};
use serde_json::Value;

/// The compact shape carries warnings at the top level only when present.
#[derive(Serialize)]
struct Compact<'a, T> {
    #[serde(flatten)]
    data: &'a T,
    warnings: &'a [String],
}

/// List and tree projections share a top-level records field.
#[derive(Serialize)]
pub(crate) struct Rows<T> {
    pub records: T,
}

/// The requested local date remains independent of the client's clock.
#[derive(Serialize)]
pub(crate) struct Day<'a> {
    pub date: Date,
    pub tz: &'a str,
    pub records: Forest<'a>,
}

/// A flat query result and the caller's context preference.
pub(crate) struct List<'a>(pub &'a [Record], pub bool);

/// Ordered children and the caller's context preference.
pub(crate) struct Forest<'a>(pub &'a [TreeNode], pub bool);

/// Reuse the record schema. Never leak work context on a compact read without --full.
#[derive(Serialize)]
struct Row<'a> {
    #[serde(flatten)]
    record: &'a Record,
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<&'a WorkContext>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    activity: &'a [&'static str],
    #[serde(skip_serializing_if = "Option::is_none")]
    children: Option<Forest<'a>>,
}

impl Serialize for List<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|record| Row {
            record,
            context: self.1.then_some(&record.context),
            activity: &[],
            children: None,
        }))
    }
}

impl Serialize for Forest<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|node| Row {
            record: &node.record,
            context: self.1.then_some(&node.record.context),
            activity: &node.activity,
            children: (!node.children.is_empty()).then_some(Forest(&node.children, self.1)),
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
