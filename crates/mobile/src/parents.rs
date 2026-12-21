//! Project just the parent labels and a stable continuation into the platform picker.
use super::{
    error::{Fault, Result, id, optional},
    gate::Mobile,
};
use sillok::{
    local::api::{Reply, Request},
    vault::parents::{After, Label, Lookup},
};

#[derive(uniffi::Record)]
pub struct ParentCursor {
    pub updated: i64,
    pub item: String,
}

#[derive(uniffi::Record)]
pub struct ParentFilter {
    pub archive: String,
    pub excluding: String,
    pub chosen: String,
    pub text: String,
    pub completed: bool,
    pub exact_task: bool,
    pub after: Option<ParentCursor>,
}

#[derive(uniffi::Record)]
pub struct ParentLabel {
    pub item: String,
    pub title: String,
    pub completed: bool,
}

impl From<Label> for ParentLabel {
    fn from(label: Label) -> Self {
        Self {
            item: label.id.to_string(),
            title: label.title,
            completed: label.completed,
        }
    }
}

#[derive(uniffi::Record)]
pub struct ParentOptions {
    pub selected: Option<ParentLabel>,
    pub rows: Vec<ParentLabel>,
    pub next: Option<ParentCursor>,
}

impl ParentFilter {
    /// Conditions have no current item to exclude. An editor excludes its own entire branch.
    fn lookup(self) -> Result<Lookup> {
        let (archive, chosen, exclude) = match (
            id(&self.archive),
            optional(&self.chosen),
            optional(&self.excluding),
        ) {
            (Ok(archive), Ok(chosen), Ok(exclude)) => {
                (archive, chosen, exclude.into_iter().collect())
            }
            (Err(e), ..) | (_, Err(e), _) | (.., Err(e)) => return Err(e),
        };
        let after = match self.after {
            Some(cursor) => match id(&cursor.item) {
                Ok(item) => Some(After {
                    updated: cursor.updated,
                    item,
                }),
                Err(e) => return Err(e),
            },
            None => None,
        };
        Ok(Lookup {
            archive,
            chosen,
            exclude,
            text: self.text,
            completed: self.completed,
            exact_task: self.exact_task,
            after,
            number: None,
        })
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// Independent of the current list, selection and calendar date.
    pub async fn find_parents(&self, filter: ParentFilter) -> Result<ParentOptions> {
        let input = match filter.lookup() {
            Ok(value) => value,
            Err(e) => return Err(e),
        };
        match self.request(Request::Parents(input)).await {
            Ok(Reply::Parents(page)) => Ok(ParentOptions {
                selected: page.selected.map(ParentLabel::from),
                rows: page.items.into_iter().map(ParentLabel::from).collect(),
                next: page.next.map(|c| ParentCursor {
                    updated: c.updated,
                    item: c.item.to_string(),
                }),
            }),
            Ok(_) => Err(Fault::Failed),
            Err(e) => Err(e),
        }
    }
}
