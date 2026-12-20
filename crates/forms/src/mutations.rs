//! Form submission is atomic. Irrelevant field changes never reset a routine.

use super::{
    edit::{Creation, Editor},
    schedule::{RuleField, Schedule},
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
        if latest.archive != self.key.archive
            || latest.item.id != self.key.item
            || self.item.id != self.key.item
        {
            return false;
        }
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
        let timing =
            self.schedule.changed || (self.creation == Creation::Chore) != prior.plan.is_some();
        let mut overlap = latest.reason.is_some()
            || prior.revision != latest.revision
                && (timing || self.schedule.alerts_changed && latest.plan.is_none())
            || prior.alert_version != latest.alert_version && self.schedule.alerts_changed;
        // Check every overlapping field before changing any of them.
        macro_rules! conflicts{
            ($($field:ident),+) => {$(
                overlap |= prior.item.$field!=latest.item.$field && prior.item.$field!=self.item.$field && latest.item.$field!=self.item.$field;
            )+}
        }
        conflicts!(
            title, due, note, purpose, parent, categories, tags, status, kind, icon, accent
        );
        if (!force && overlap) || latest.reason.is_some() {
            self.conflict = Some(latest);
            return false;
        }
        macro_rules! merge{
            ($($field:ident),+) => {$(
                if prior.item.$field==self.item.$field && latest.item.$field!=self.item.$field{
                    self.item.$field.clone_from(&latest.item.$field);
                }
            )+}
        }
        merge!(
            title, due, note, purpose, parent, categories, tags, status, kind, icon, accent
        );
        if !timing && prior.revision != latest.revision {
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
        if prior.alert_version != latest.alert_version && !self.schedule.alerts_changed {
            let settings = &latest.reminder;
            self.schedule.enabled = settings.enabled;
            self.schedule.strong = settings.strong;
            self.schedule.sensitive = settings.sensitive;
            self.schedule.defer = settings.defer;
            self.schedule.quiet = settings.quiet.is_some();
            if let Some(hours) = settings.quiet {
                self.schedule
                    .fields
                    .insert(RuleField::QuietFrom, super::schedule::clock(hours.start));
                self.schedule
                    .fields
                    .insert(RuleField::QuietUntil, super::schedule::clock(hours.end));
            }
        }
        if self.creation != Creation::Chore && self.creation != Creation::Log {
            self.creation = match self.item.kind {
                sillok_core::task::Kind::Task => Creation::Task,
                sillok_core::task::Kind::Objective => Creation::Objective,
            };
        }
        self.conflict = None;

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
