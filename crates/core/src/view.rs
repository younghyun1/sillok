//! Saved predicates have a fixed shape, bounded complexity and closed vocabulary.

use crate::{
    Error, Result,
    schedule::rule::{Cadence, Pattern},
    task::{Item, Kind, Label, Status},
};
use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A stable group for filtering schedules independent of their exact step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Frequency {
    Once,
    Elapsed,
    Hourly,
    Daily,
    Weekly,
    Monthly,
    Yearly,
    After,
    Goal,
}

impl Frequency {
    /// Categorization is derived from a rule. It never alters membership.
    pub fn of(cadence: &Cadence) -> Self {
        match cadence {
            Cadence::Once => Self::Once,
            Cadence::Interval { .. } => Self::Elapsed,
            Cadence::Local { .. } => Self::Hourly,
            Cadence::After { .. } => Self::After,
            Cadence::Goal { .. } => Self::Goal,
            Cadence::Calendar { pattern, .. } => match pattern {
                Pattern::Daily => Self::Daily,
                Pattern::Weekly { .. } => Self::Weekly,
                Pattern::Monthly { .. } | Pattern::LastWeekday => Self::Monthly,
                Pattern::Yearly { .. } => Self::Yearly,
            },
        }
    }
}

/// A predicate never evaluates user-supplied programs or SQL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Predicate {
    Archive(Uuid),
    Category(Uuid),
    Tag(String),
    Status(Status),
    Parent(Uuid),
    Repository(String),
    Kind(Kind),
    Frequency(Frequency),
    Recurring,
    Due { from: Date, through: Date },
}

/// One bounded local or archive-scoped definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    pub id: Uuid,
    pub name: Label,
    pub all: Vec<Predicate>,
    pub any: Vec<Predicate>,
    pub exclude: Vec<Predicate>,
    pub compact: bool,
    pub position: i32,
    pub group: Grouping,
}

/// Grouping is presentation only.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grouping {
    None,
    Archive,
    Parent,
    Day,
    Status,
}

/// Everything needed for filtering one row. Ancestors are fetched once per page.
pub struct Subject<'a> {
    pub archive: Uuid,
    pub item: &'a Item,
    pub ancestors: &'a [Uuid],
    pub repository: Option<&'a str>,
    pub frequency: Option<Frequency>,
}

impl View {
    /// Reject a dangling reference even when it is only used by an exclusion.
    pub fn validate(&self, mut exists: impl FnMut(&Predicate) -> bool) -> Result<()> {
        if self.id.is_nil() || self.all.len() + self.any.len() + self.exclude.len() > 64 {
            return Err(Error::Limit);
        }
        for p in self.all.iter().chain(&self.any).chain(&self.exclude) {
            if matches!(p,Predicate::Due{from,through} if through<from)
                || matches!(p,Predicate::Tag(value)|Predicate::Repository(value) if value.is_empty() || value.len()>1024)
            {
                return Err(Error::Invalid("filter"));
            }
            if !exists(p) {
                return Err(Error::Reference);
            }
        }
        Ok(())
    }

    /// Evaluate only a validated definition on an authorized item.
    pub fn includes(&self, subject: &Subject<'_>) -> bool {
        let test = |p: &Predicate| match p {
            Predicate::Archive(id) => *id == subject.archive,
            Predicate::Category(id) => {
                subject.item.categories.contains(id) || subject.ancestors.contains(id)
            }
            Predicate::Tag(tag) => subject.item.tags.contains(tag),
            Predicate::Status(status) => *status == subject.item.status,
            Predicate::Parent(id) => subject.item.parent == Some(*id),
            Predicate::Repository(path) => subject.repository == Some(path.as_str()),
            Predicate::Kind(kind) => subject.item.kind == *kind,
            Predicate::Frequency(freq) => subject.frequency == Some(*freq),
            Predicate::Recurring => !matches!(subject.frequency, None | Some(Frequency::Once)),
            Predicate::Due { from, through } => subject
                .item
                .due
                .is_some_and(|date| (*from..=*through).contains(&date)),
        };
        self.all.iter().all(test)
            && (self.any.is_empty() || self.any.iter().any(test))
            && !self.exclude.iter().any(test)
    }
}

/// Prevent category cycles including ones that arrive in an offline merge.
pub fn validate_parent(
    id: Uuid,
    mut parent: Option<Uuid>,
    mut lookup: impl FnMut(Uuid) -> Result<Option<Uuid>>,
) -> Result<()> {
    for _ in 0..7 {
        let next = match parent {
            Some(value) if value != id => value,
            Some(_) => return Err(Error::Invalid("category cycle")),
            None => return Ok(()),
        };
        parent = match lookup(next) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
    }
    if parent.is_some() {
        Err(Error::Limit)
    } else {
        Ok(())
    }
}
