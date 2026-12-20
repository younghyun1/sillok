//! Command results before rendering, and the output mode.

use serde_json::Value;

/// How the result should appear in compact mode.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum Shape {
    /// A write: print the affected ids, one per line.
    Ids(Vec<String>),
    /// A read: print `data` as one line of JSON.
    Data,
    /// Fully formatted JSON for a specific caller. No second object graph crosses IPC.
    Serialized(String),
    /// Plain text (for example `guide`).
    Text(String),
    /// The command already streamed its output (for example `export`).
    Streamed,
}

/// A command's result.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Outcome {
    pub command: std::borrow::Cow<'static, str>,
    pub shape: Shape,
    /// Payload of the JSON envelope, and of compact reads.
    pub data: Value,
    pub human: Option<String>,
    pub warnings: Vec<String>,
}

impl Outcome {
    /// Result of a write that affected `ids`.
    pub fn write(command: &'static str, ids: Vec<String>, data: Value) -> Self {
        Self {
            command: command.into(),
            shape: Shape::Ids(ids),
            data,
            human: None,
            warnings: Vec::new(),
        }
    }

    /// Result of a read.
    pub fn read(command: &'static str, data: Value) -> Self {
        Self {
            command: command.into(),
            shape: Shape::Data,
            data,
            human: None,
            warnings: Vec::new(),
        }
    }

    /// Plain-text result.
    pub fn text(command: &'static str, text: String) -> Self {
        Self {
            command: command.into(),
            shape: Shape::Text(text.clone()),
            data: serde_json::json!({ "text": text }),
            human: None,
            warnings: Vec::new(),
        }
    }

    /// Result whose output was already written.
    pub fn streamed(command: &'static str, data: Value) -> Self {
        Self {
            command: command.into(),
            shape: Shape::Streamed,
            data,
            human: None,
            warnings: Vec::new(),
        }
    }

    /// A record list borrows the projection until serialization, then owns a single result string.
    pub(crate) fn serialized(command: &'static str, text: String) -> Self {
        Self {
            command: command.into(),
            shape: Shape::Serialized(text),
            data: Value::Null,
            human: None,
            warnings: Vec::new(),
        }
    }

    /// Adds readable text for `--human`.
    pub fn with_human(mut self, text: String) -> Self {
        self.human = Some(text);
        self
    }

    /// Appends warnings.
    pub fn with_warnings(mut self, warnings: Vec<String>) -> Self {
        self.warnings.extend(warnings);
        self
    }
}

/// Output mode.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Token-lean default for agents.
    #[default]
    Compact,
    /// Full envelope.
    Json,
    /// Readable text.
    Human,
}

impl Mode {
    /// Omit the default preference from ordinary local requests.
    pub(crate) fn compact(&self) -> bool {
        *self == Self::Compact
    }

    /// Flags win; otherwise `SILLOK_OUTPUT`; otherwise compact.
    pub fn resolve(json: bool, human: bool) -> Self {
        if json {
            return Self::Json;
        }
        if human {
            return Self::Human;
        }
        match std::env::var("SILLOK_OUTPUT") {
            Ok(value) => match value.trim() {
                "json" => Self::Json,
                "human" => Self::Human,
                _ => Self::Compact,
            },
            Err(_) => Self::Compact,
        }
    }
}
