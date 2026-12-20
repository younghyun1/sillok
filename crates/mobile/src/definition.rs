//! Versioned organization forms shared by the two mobile interfaces.
use super::{
    criteria::{self, Clause, Criterion},
    error::{Fault, Result, id, optional},
    gate::Mobile,
    library::ItemRef,
};
use sillok_core::{
    task::{Category, Change, Label},
    view::{Grouping, View},
};
use uuid::Uuid;

#[derive(uniffi::Record)]
pub struct Definition {
    pub archive: String,
    pub saved_view: bool,
    pub original: Option<ItemRef>,
    pub name: String,
    pub position: String,
    pub icon: String,
    pub accent: String,
    pub parent: String,
    pub terms: Vec<Criterion>,
    pub compact: bool,
    pub group_by: String,
}

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// Populate the entire form from a single coherent library snapshot.
    pub async fn definition(
        &self,
        archive: String,
        saved_view: bool,
        existing: Option<ItemRef>,
    ) -> Result<Definition> {
        let scope = match id(&archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut form = Definition {
            archive,
            saved_view,
            original: existing,
            name: String::new(),
            position: "0".into(),
            icon: String::new(),
            accent: String::new(),
            parent: String::new(),
            terms: Vec::new(),
            compact: false,
            group_by: "none".into(),
        };
        let Some(target) = &form.original else {
            return Ok(form);
        };
        let key = match target.key() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let base = match target.observed() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if key.archive != scope {
            return Err(Fault::Denied);
        }
        let state = match self.state().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if saved_view {
            let entry = state
                .catalog
                .views
                .into_iter()
                .find(|(a, v, f)| *a == scope && *v == base && f.id == key.item);
            let Some((_, _, view)) = entry else {
                return Err(Fault::Conflict);
            };
            form.name = view.name.to_string();
            form.position = view.position.to_string();
            form.compact = view.compact;
            let grouping = match criteria::name(view.group) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            form.group_by = grouping;
            for (clause, terms) in [
                (Clause::All, view.all),
                (Clause::AnyMatch, view.any),
                (Clause::Exclude, view.exclude),
            ] {
                for term in terms {
                    let row = match Criterion::from_predicate(clause, term) {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    };
                    form.terms.push(row);
                }
            }
        } else {
            let entry = state
                .catalog
                .groups
                .into_iter()
                .find(|(a, v, g)| *a == scope && *v == base && g.id == key.item);
            let Some((_, _, category)) = entry else {
                return Err(Fault::Conflict);
            };
            form.name = category.name.to_string();
            form.position = category.position.to_string();
            form.icon = category.icon;
            if let Some(value) = category.accent {
                form.accent = format!("#{value:06X}");
            }
            if let Some(parent) = category.parent {
                form.parent = parent.to_string();
            }
        }
        Ok(form)
    }
}

impl Definition {
    /// Never silently move a definition or discard conditions during a stale edit.
    pub(super) fn command(self) -> Result<(Uuid, Uuid, Change)> {
        let archive = match id(&self.archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let (key, base) = match self.original {
            Some(target) => {
                let item = match target.key() {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let observed = match target.observed() {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if item.archive != archive {
                    return Err(Fault::Denied);
                }
                (item.item, Some(observed))
            }
            None => (Uuid::now_v7(), None),
        };
        let name = match Label::try_new(self.name) {
            Ok(v) => v,
            Err(_) => return Err("Enter a name up to 96 characters.".into()),
        };
        let position = match self.position.trim().parse::<i32>() {
            Ok(v) => v,
            Err(_) => return Err("Sort order must be a whole number.".into()),
        };
        let action = if self.saved_view {
            if self.terms.len() > 64 {
                return Err("Use at most 64 conditions.".into());
            }
            let group = match criteria::parse::<Grouping>(self.group_by) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let mut view = View {
                id: key,
                name,
                all: Vec::new(),
                any: Vec::new(),
                exclude: Vec::new(),
                compact: self.compact,
                position,
                group,
            };
            for row in self.terms {
                let clause = row.clause;
                let predicate = match row.predicate() {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                match clause {
                    Clause::All => view.all.push(predicate),
                    Clause::AnyMatch => view.any.push(predicate),
                    Clause::Exclude => view.exclude.push(predicate),
                }
            }
            Change::Filter { base, view }
        } else {
            let parent = match optional(&self.parent) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let color = self.accent.trim().trim_start_matches('#');
            let accent = if color.is_empty() {
                None
            } else {
                match u32::from_str_radix(color, 16) {
                    Ok(v) if color.len() == 6 => Some(v),
                    _ => return Err("Use a six-digit accent, such as #12665C.".into()),
                }
            };
            if self.icon.chars().count() > 16 {
                return Err("Use up to 16 characters for the icon.".into());
            }
            Change::Group {
                base,
                category: Category {
                    id: key,
                    name,
                    parent,
                    icon: self.icon,
                    accent,
                    position,
                },
            }
        };
        Ok((archive, key, action))
    }
}
