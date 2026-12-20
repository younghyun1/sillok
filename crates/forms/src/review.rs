//! Prepare an explicit three-way edit preview. Only a subsequent, independently
//! version-checked save may publish the proposal.
use super::{
    edit::Editor,
    schedule::{RuleField, Schedule},
};
use sillok_core::{client::Detail, task::Reminder};

/// Present the remote value alongside the editable form, including schedules
/// and reminders whose version can change independently of the title.
pub fn changes(prior: &Detail, current: &Detail) -> Vec<String> {
    let mut lines = Vec::new();
    macro_rules! changed {
        ($field:ident,$label:expr,$render:expr) => {
            if prior.item.$field != current.item.$field {
                lines.push(format!("{} · {}", $label, $render));
            }
        };
    }
    let item = &current.item;
    changed!(title, "Title", &item.title);
    changed!(purpose, "Purpose", optional(item.purpose.as_deref()));
    changed!(note, "Notes", optional(item.note.as_deref()));
    changed!(status, "Status", format!("{:?}", item.status));
    changed!(kind, "Kind", format!("{:?}", item.kind));
    changed!(
        tags,
        "Tags",
        if item.tags.is_empty() {
            "None".to_owned()
        } else {
            item.tags.join(", ")
        }
    );
    changed!(icon, "Icon", optional(Some(&item.icon)));
    changed!(
        accent,
        "Accent",
        match item.accent {
            Some(v) => format!("#{v:06X}"),
            None => "None".into(),
        }
    );
    changed!(
        due,
        "Due",
        match item.due {
            Some(v) => v.to_string(),
            None => "None".into(),
        }
    );
    changed!(
        parent,
        "Parent",
        match item.parent {
            Some(v) => v.to_string(),
            None => "None".into(),
        }
    );
    changed!(
        categories,
        "Categories",
        if item.categories.is_empty() {
            "None".to_owned()
        } else {
            item.categories
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        }
    );
    if prior.revision != current.revision {
        let plan = match &current.plan {
            Some(plan) => {
                let rule = Schedule::load(plan, &current.reminder);
                format!(
                    "{} · {} · {} · {} · {} · every {} · {}",
                    rule.preset.label(),
                    rule.get(RuleField::Start),
                    rule.get(RuleField::Times),
                    rule.get(RuleField::Zone),
                    rule.get(RuleField::Assignee),
                    rule.get(RuleField::Step),
                    plan.from
                )
            }
            None => "Stopped".into(),
        };
        lines.push(format!("Schedule · {plan}"));
    }
    if prior.alert_version != current.alert_version {
        lines.push(reminder(&current.reminder));
    }
    if let Some(reason) = &current.reason {
        lines.push(format!("Moved to Trash · {reason}"));
    }
    lines
}

fn optional(value: Option<&str>) -> &str {
    match value {
        Some(text) if !text.is_empty() => text,
        _ => "None",
    }
}

fn reminder(value: &Reminder) -> String {
    if !value.enabled {
        return "Reminders · Off".into();
    }
    let mut line = if value.strong {
        "Reminders · Strong alarm".to_owned()
    } else {
        "Reminders · Notification".into()
    };
    if let Some(hours) = value.quiet {
        line.push_str(&format!(" · quiet {} to {}", hours.start, hours.end));
    }
    if value.defer {
        line.push_str(" · defer");
    }
    if value.sensitive {
        line.push_str(" · private");
    }
    line
}

impl Editor {
    /// Return the merged proposal with the exact reviewed base. Never force a
    /// merge if the review was prepared against a different task or a deletion.
    pub fn review(&mut self, latest: Box<Detail>) -> Result<(bool, Vec<String>), &'static str> {
        let Some(prior) = self.prior.as_deref() else {
            return Err("Reopen the original item or keep a separate copy.");
        };
        if prior.archive != self.key.archive
            || prior.item.id != self.key.item
            || Some(prior.version) != self.base
            || latest.archive != self.key.archive
            || latest.item.id != self.key.item
            || latest.reason.is_some()
        {
            return Err("Review the current item in its archive first.");
        }
        let rows = changes(prior, &latest);
        match self.read_fields() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let merged = self.reconcile(latest, false);
        if !merged {
            let Some(other) = self.conflict.take() else {
                return Err("The current version is not available.");
            };
            if !self.reconcile(other, true) {
                return Err("This change needs a separate copy.");
            }
        }
        self.dirty = true;
        Ok((!merged, rows))
    }
}
