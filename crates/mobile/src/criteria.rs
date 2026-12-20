//! Typed condition rows for the native saved-view editors. A value is
//! parsed by the Rust schema for its field before any write is submitted.
use crate::error::{Fault, Result, id};
use serde::{Serialize, de::DeserializeOwned};
use sillok_core::view::Predicate;

#[derive(uniffi::Enum, Copy, Clone)]
pub enum Clause {
    All,
    AnyMatch,
    Exclude,
}

#[derive(uniffi::Enum, Copy, Clone)]
pub enum MatchField {
    Recurring,
    Frequency,
    Category,
    Status,
    Tag,
    Archive,
    Kind,
    Repository,
    Parent,
    Due,
}

#[derive(uniffi::Record)]
pub struct Criterion {
    pub clause: Clause,
    pub field: MatchField,
    pub value: String,
    pub through: String,
}

/// Use the canonical serialized names across Swift, Kotlin and the browser.
pub(super) fn name(value: impl Serialize) -> Result<String> {
    let json = match serde_json::to_value(value) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match json {
        serde_json::Value::String(v) => Ok(v),
        _ => Err(Fault::Failed),
    }
}

/// Typed enum and date parsing never interpolates untrusted input into JSON.
pub(super) fn parse<T: DeserializeOwned>(value: String) -> Result<T> {
    match serde_json::from_value(serde_json::Value::String(value)) {
        Ok(v) => Ok(v),
        Err(_) => Err("Check the filter value and dates.".into()),
    }
}

impl Criterion {
    /// Preserve grouping when a user edits just the label or position.
    pub(super) fn from_predicate(clause: Clause, term: Predicate) -> Result<Self> {
        use MatchField as F;
        let mut through = String::new();
        let (field, value) = match term {
            Predicate::Recurring => (F::Recurring, String::new()),
            Predicate::Category(v) => (F::Category, v.to_string()),
            Predicate::Archive(v) => (F::Archive, v.to_string()),
            Predicate::Parent(v) => (F::Parent, v.to_string()),
            Predicate::Repository(v) => (F::Repository, v),
            Predicate::Tag(v) => (F::Tag, v),
            Predicate::Frequency(v) => {
                let value = match name(v) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                (F::Frequency, value)
            }
            Predicate::Status(v) => {
                let value = match name(v) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                (F::Status, value)
            }
            Predicate::Kind(v) => {
                let value = match name(v) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                (F::Kind, value)
            }
            Predicate::Due { from, through: end } => {
                through = end.to_string();
                (F::Due, from.to_string())
            }
        };
        Ok(Self {
            clause,
            field,
            value,
            through,
        })
    }

    /// A category or parent is resolved in the view's own archive.
    pub(super) fn predicate(self) -> Result<Predicate> {
        use MatchField as F;
        let value = self.value;
        let term = match self.field {
            F::Recurring => Predicate::Recurring,
            F::Tag => Predicate::Tag(value),
            F::Repository => Predicate::Repository(value),
            F::Category | F::Archive | F::Parent => {
                let key = match id(&value) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                match self.field {
                    F::Category => Predicate::Category(key),
                    F::Archive => Predicate::Archive(key),
                    _ => Predicate::Parent(key),
                }
            }
            F::Frequency => {
                let v = match parse(value) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Predicate::Frequency(v)
            }
            F::Status => {
                let v = match parse(value) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Predicate::Status(v)
            }
            F::Kind => {
                let v = match parse(value) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Predicate::Kind(v)
            }
            F::Due => {
                let from = match parse(value) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let through = match parse(self.through) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if from > through {
                    return Err("Choose a date on or after the start.".into());
                }
                Predicate::Due { from, through }
            }
        };
        Ok(term)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillok_core::{
        task::{Kind, Status},
        view::Frequency,
    };
    use uuid::Uuid;

    /// Loading an existing view, renaming and saving it must not widen the query.
    #[test]
    fn native_filter_round_trip() -> Result<()> {
        let day = jiff::civil::date(2028, 2, 29);
        for value in [
            Predicate::Recurring,
            Predicate::Tag("home".into()),
            Predicate::Archive(Uuid::now_v7()),
            Predicate::Frequency(Frequency::After),
            Predicate::Parent(Uuid::now_v7()),
            Predicate::Status(Status::Blocked),
            Predicate::Repository("/demo".into()),
            Predicate::Category(Uuid::now_v7()),
            Predicate::Due {
                from: day,
                through: day,
            },
            Predicate::Kind(Kind::Task),
        ] {
            let row = match Criterion::from_predicate(Clause::Exclude, value.clone()) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            assert!(matches!(row.clause, Clause::Exclude));
            let again = match row.predicate() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            assert_eq!(again, value);
        }
        Ok(())
    }
}
