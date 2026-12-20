//! Form submission is atomic. Irrelevant field changes never reset a routine.

use super::{
    edit::{Creation, Editor},
    schedule::Schedule,
};
use jiff::Timestamp;
use sillok_core::{
    client::{Detail, Mutation},
    task::{Change, Reminder},
};
use uuid::Uuid;

/// Allocate the identity before the helper commit so retry and undo refer to one event.
pub fn change(change: Change) -> Mutation {
    Mutation {
        id: Uuid::now_v7(),
        change,
    }
}

impl Editor {
    /// Compose at most three commands, all for the same archive and item.
    pub fn commands(
        &mut self,
        now: Timestamp,
        device: Uuid,
        shared: bool,
    ) -> Result<Vec<Mutation>, &'static str> {
        match self.read_fields() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if self.conflict.is_some() {
            return Err("Resolve the newer version before saving.");
        }
        let old = self.prior.as_deref();
        if self.base.is_some() && old.is_none() {
            return Err("Wait for the current item to load.");
        }
        if old.is_some_and(|d| d.reason.is_some()) {
            return Err("Restore the item before changing it.");
        }
        let item = self.key.item;
        let mut edits = Vec::with_capacity(3);
        if old.is_none_or(|value| value.item != self.item) {
            edits.push(change(Change::Save {
                base: self.base,
                item: Box::new(self.item.clone()),
            }));
        }
        let existing = old.and_then(|value| value.plan.as_ref());
        let enabled = self.creation == Creation::Chore;
        let schedule_changed = enabled != existing.is_some() || enabled && self.schedule.changed;
        if schedule_changed {
            let plan = if enabled {
                let value = match self.schedule.plan(existing, now, device, shared) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Some(Box::new(value))
            } else {
                None
            };
            edits.push(change(Change::Schedule {
                base: old.and_then(|d| d.revision),
                item,
                plan,
            }));
        }
        if enabled && (self.schedule.alerts_changed || existing.is_none()) {
            let settings = match self.schedule.reminder() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            edits.push(change(Change::Remind {
                seen: Vec::new(),
                base: old.and_then(|v| v.alert_version),
                item,
                settings,
            }));
        } else if !enabled && existing.is_some() && old.is_some_and(|v| v.reminder.enabled) {
            edits.push(change(Change::Remind {
                seen: Vec::new(),
                base: old.and_then(|v| v.alert_version),
                item,
                settings: Reminder::default(),
            }));
        }
        Ok(edits)
    }

    /// Merge disjoint field edits. A rule and its assignment always move together.
    pub fn reconcile(&mut self, latest: Box<Detail>, force: bool) -> bool {
        if self.prior.is_none() {
            if !force && self.base != Some(latest.version) {
                self.conflict = Some(latest);
                return false;
            }
            self.base = Some(latest.version);
            self.prior = Some(latest);
            return true;
        };
        if self.read_fields().is_err() {
            self.conflict = Some(latest);
            return false;
        }
        let Some(prior) = &self.prior else {
            return false;
        };
        let mut overlap = latest.reason.is_some()
            || prior.revision != latest.revision && self.schedule.changed
            || prior.alert_version != latest.alert_version && self.schedule.alerts_changed;
        let mut merged = self.item.clone();
        macro_rules! fields{
            ($($field:ident),+) => {$(
                if prior.item.$field!=latest.item.$field{
                    if prior.item.$field==self.item.$field{merged.$field=latest.item.$field.clone();}
                    else if latest.item.$field!=self.item.$field{overlap=true;}
                }
            )+}
        }
        fields!(
            title, due, note, purpose, parent, categories, tags, status, kind, icon, accent
        );
        if (!force && overlap) || latest.reason.is_some() {
            self.conflict = Some(latest);
            return false;
        }
        if !self.schedule.changed && prior.revision != latest.revision {
            match latest.plan.as_ref() {
                Some(plan) => {
                    let alerts = match self.schedule.reminder() {
                        Ok(value) if self.schedule.alerts_changed => value,
                        _ => latest.reminder.clone(),
                    };
                    let dirty = self.schedule.alerts_changed;
                    self.schedule = Schedule::load(plan, &alerts);
                    self.schedule.alerts_changed = dirty;
                    self.creation = Creation::Chore;
                }
                None => self.creation = Creation::Task,
            }
        }
        self.item = merged;
        self.fields();
        self.base = Some(latest.version);
        self.prior = Some(latest);
        true
    }

    /// Copy only visible task fields. Memberships, parents, history, muted state and reminders stay behind.
    pub fn duplicate(&mut self, archive: Uuid) {
        self.key.archive = archive;
        self.key.item = Uuid::now_v7();
        self.item.id = self.key.item;
        self.item.categories.clear();
        self.item.parent = None;
        self.parent.clear();
        self.schedule.enabled = false;
        self.schedule.follow = false;
        self.schedule
            .set(super::schedule::RuleField::Assignee, "anyone".into());
        self.prior = None;
        self.base = None;
        self.conflict = None;
        self.dirty = true;
    }
}
