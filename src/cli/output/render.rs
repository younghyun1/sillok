//! Printing results and errors.
//!
//! Data goes to stdout and nothing else does: errors, warnings, and logs go
//! to stderr, so `id=$(sillok note ...)` captures only the id.

use std::io::{ErrorKind, Write};

use serde::Serialize;
use serde_json::{Value, json};

use crate::cli::output::outcome::{Mode, Outcome, Shape};
use crate::domain::time::Timestamp;
use crate::error::SillokError;

/// Both the iterative tree writer and ordinary envelopes share the same metadata and ordering.
#[derive(Serialize)]
pub(super) struct Header<'a> {
    ok: bool,
    command: &'a str,
    generated_at: Timestamp,
}
impl<'a> Header<'a> {
    pub(super) fn new(command: &'a str) -> Self {
        Self {
            ok: true,
            command,
            generated_at: Timestamp::now(),
        }
    }
}

#[derive(Serialize)]
struct Envelope<'a, T> {
    #[serde(flatten)]
    header: Header<'a>,
    data: &'a T,
    warnings: &'a [String],
}

/// Borrow the payload until encoding, including large forests and optional warnings.
pub(super) fn envelope(
    command: &str,
    data: &impl Serialize,
    warnings: &[String],
) -> Result<String, SillokError> {
    let envelope = Envelope {
        header: Header::new(command),
        data,
        warnings,
    };
    let text = match serde_json::to_string(&envelope) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(text)
}

/// Prints a successful result.
pub fn print_success(outcome: Outcome, mode: Mode) -> Result<(), SillokError> {
    let Outcome {
        command,
        shape,
        mut data,
        human,
        warnings,
    } = outcome;
    let stdout_text = match (mode, shape) {
        (_, Shape::Serialized(text)) => Some(text),
        (Mode::Compact, Shape::Ids(ids)) => {
            print_warnings(&warnings, mode);
            if ids.is_empty() {
                None
            } else {
                Some(ids.join("\n"))
            }
        }
        (Mode::Compact, Shape::Data) => {
            if !warnings.is_empty()
                && let Value::Object(map) = &mut data
            {
                map.insert("warnings".to_string(), json!(warnings));
            }
            match serde_json::to_string(&data) {
                Ok(text) => Some(text),
                Err(error) => return Err(error.into()),
            }
        }
        (Mode::Compact, Shape::Text(text)) => {
            print_warnings(&warnings, mode);
            Some(text)
        }
        (Mode::Compact | Mode::Json, Shape::Streamed) => {
            print_warnings(&warnings, mode);
            None
        }
        (Mode::Json, _) => {
            let text = match envelope(&command, &data, &warnings) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            Some(text)
        }
        (Mode::Human, shape) => {
            print_warnings(&warnings, mode);
            match (human, shape) {
                (Some(text), _) => Some(text),
                (None, Shape::Text(text)) => Some(text),
                (None, Shape::Streamed) => None,
                (None, _) => match serde_json::to_string_pretty(&data) {
                    Ok(text) => Some(text),
                    Err(error) => return Err(error.into()),
                },
            }
        }
    };
    match stdout_text {
        Some(text) => write_stdout(&text),
        None => Ok(()),
    }
}

/// Prints a failure to stderr.
pub fn print_failure(command: &'static str, error: &SillokError, mode: Mode) {
    let text = match mode {
        Mode::Compact => json!({ "error": error.code(), "message": error.to_string() }).to_string(),
        Mode::Json => json!({
            "ok": false,
            "command": command,
            "generated_at": Timestamp::now(),
            "error": { "code": error.code(), "message": error.to_string() },
        })
        .to_string(),
        Mode::Human => format!("error ({}): {error}", error.code()),
    };
    let mut stderr = std::io::stderr().lock();
    match writeln!(stderr, "{text}") {
        Ok(()) | Err(_) => {}
    }
}

fn print_warnings(warnings: &[String], mode: Mode) {
    if warnings.is_empty() {
        return;
    }
    let text = match mode {
        Mode::Human => warnings
            .iter()
            .map(|warning| format!("warning: {warning}"))
            .collect::<Vec<_>>()
            .join("\n"),
        Mode::Compact | Mode::Json => json!({ "warnings": warnings }).to_string(),
    };
    let mut stderr = std::io::stderr().lock();
    match writeln!(stderr, "{text}") {
        Ok(()) | Err(_) => {}
    }
}

/// Writes one block to stdout. A closed pipe (`sillok export | head`) is
/// not an error: the reader got what it wanted.
pub fn write_stdout(text: &str) -> Result<(), SillokError> {
    let mut stdout = std::io::stdout().lock();
    match writeln!(stdout, "{text}") {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(error.into()),
    }
}
