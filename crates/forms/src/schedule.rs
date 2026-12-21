//! A lossless Jiff rule editor. Text fields may be incomplete between keystrokes.

use jiff::civil::{Date, Time};
use serde::{Deserialize, Serialize};
use sillok_core::{
    policy::Assignment,
    schedule::rule::{Cadence, EVERY_DAY, Hours, Pattern, Period},
    task::{Plan, Reminder},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Preset {
    Once,
    Interval,
    Local,
    #[default]
    Daily,
    Weekly,
    Monthly,
    LastWeekday,
    Yearly,
    After,
    DailyGoal,
    WeeklyGoal,
}

impl Preset {
    pub const ALL: [Self; 11] = [
        Self::Once,
        Self::Daily,
        Self::Local,
        Self::Weekly,
        Self::Interval,
        Self::Monthly,
        Self::LastWeekday,
        Self::Yearly,
        Self::After,
        Self::DailyGoal,
        Self::WeeklyGoal,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Once => "Once",
            Self::Daily => "Daily",
            Self::Local => "Hourly",
            Self::Weekly => "Weekly",
            Self::Interval => "Interval",
            Self::Monthly => "Monthly",
            Self::LastWeekday => "Last weekday",
            Self::Yearly => "Yearly",
            Self::After => "After completion",
            Self::DailyGoal => "Daily goal",
            Self::WeeklyGoal => "Weekly goal",
        }
    }
}

/// Each control is independently addressable by the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum RuleField {
    Start,
    Times,
    Through,
    Count,
    Zone,
    Step,
    WindowStart,
    WindowEnd,
    MonthDay,
    Month,
    WeekStart,
    Target,
    QuietFrom,
    QuietUntil,
    PauseFrom,
    PauseUntil,
    Unit,
    Scale,
    Amount,
    Assignee,
    Missing,
    Defer,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    pub preset: Preset,
    pub fields: std::collections::BTreeMap<RuleField, String>,
    pub days: u8,
    pub advanced: bool,
    pub quiet: bool,
    pub defer: bool,
    pub strong: bool,
    pub sensitive: bool,
    pub enabled: bool,
    pub follow: bool,
    pub last: bool,
    pub clear_pauses: bool,
    pub changed: bool,
    pub alerts_changed: bool,
}

impl Schedule {
    /// Initial values expose the schedule zone and the next start before committing.
    pub fn new(date: Date, zone: &str, time: Time) -> Self {
        use RuleField::*;
        let mut form = Self {
            days: EVERY_DAY,
            defer: true,
            enabled: true,
            ..Self::default()
        };
        for (key, value) in [
            (Start, date.to_string()),
            (Zone, zone.to_owned()),
            (Times, clock(time)),
            (Step, "1".into()),
            (WindowEnd, "18:00".into()),
            (QuietFrom, "22:00".into()),
            (QuietUntil, "07:00".into()),
            (MonthDay, date.day().to_string()),
            (Month, date.month().to_string()),
            (WeekStart, "1".into()),
            (Target, "3".into()),
            (Amount, "1".into()),
            (Scale, "0".into()),
            (Assignee, "anyone".into()),
        ] {
            form.fields.insert(key, value);
        }
        form
    }

    /// Borrow the in-progress value. Absence represents an optional empty control.
    pub fn get(&self, key: RuleField) -> &str {
        match self.fields.get(&key) {
            Some(value) => value,
            None => "",
        }
    }

    /// Distinguish a change to delivery policy from a new recurrence revision.
    pub fn set(&mut self, key: RuleField, value: String) {
        match key {
            RuleField::QuietFrom | RuleField::QuietUntil | RuleField::Defer => {
                self.alerts_changed = true
            }
            _ => self.changed = true,
        }
        match key {
            RuleField::Missing => self.last = !self.last,
            RuleField::Defer => self.defer = !self.defer,
            _ => {
                self.fields.insert(key, value);
            }
        }
    }

    /// Default to whole hours for an elapsed or local interval.
    pub fn choose(&mut self, preset: Preset) {
        if self.preset == preset {
            return;
        }
        self.changed = true;
        self.preset = preset;
        let step = match preset {
            Preset::Local | Preset::After | Preset::Interval => "60",
            _ => "1",
        };
        self.fields.insert(RuleField::Step, step.into());
        if preset == Preset::Weekly && self.days == EVERY_DAY {
            self.days = 0x1f;
        }
        if preset == Preset::Local {
            self.fields.insert(RuleField::Times, "09:00".into());
            self.fields.insert(RuleField::WindowEnd, "17:00".into());
        } else if matches!(preset, Preset::Once | Preset::After | Preset::Interval)
            && let Some(times) = self.fields.get_mut(&RuleField::Times)
            && let Some(end) = times.find(',')
        {
            times.truncate(end);
        }
    }

    /// Keep assignment, scale, timezone and advanced cadence fields when opening an existing item.
    pub fn load(plan: &Plan, settings: &Reminder) -> Self {
        use RuleField::*;
        let rule = &plan.rule;
        let mut value = Self::new(rule.start.date(), &rule.zone, rule.start.time());
        value.enabled = settings.enabled;
        value.strong = settings.strong;
        value.sensitive = settings.sensitive;
        value.defer = settings.defer;
        value.follow = plan.follow_device.is_some();
        if let Some(Hours { start, end }) = settings.quiet {
            value.quiet = true;
            value.fields.insert(QuietFrom, clock(start));
            value.fields.insert(QuietUntil, clock(end));
        }
        let actor = match plan.assignment {
            Assignment::Anyone => "anyone".to_owned(),
            Assignment::Each => "each".to_owned(),
            Assignment::Member(id) => id.to_string(),
        };
        value.fields.insert(Assignee, actor);
        if let Some(day) = rule.through {
            value.fields.insert(Through, day.to_string());
        }
        if let Some(count) = rule.count {
            value.fields.insert(Count, count.to_string());
        }
        if let Some(measure) = &plan.measure {
            value.fields.insert(Amount, measure.amount.to_string());
            value.fields.insert(Scale, measure.scale.to_string());
            value.fields.insert(Unit, measure.unit.to_string());
        }
        let (preset, step) = match &rule.cadence {
            Cadence::Once => (Preset::Once, 1),
            Cadence::After { minutes } => (Preset::After, *minutes),
            Cadence::Interval { minutes, within } => {
                if let Some(window) = within {
                    value.fields.insert(WindowStart, clock(window.start));
                    value.fields.insert(WindowEnd, clock(window.end));
                }
                (Preset::Interval, *minutes)
            }
            Cadence::Local { minutes, days, end } => {
                value.days = *days;
                value.fields.insert(WindowEnd, clock(*end));
                (Preset::Local, u32::from(*minutes))
            }
            Cadence::Calendar {
                every,
                pattern,
                times,
            } => {
                value.fields.insert(Times, join(times));
                let mode = match pattern {
                    Pattern::Daily => Preset::Daily,
                    Pattern::Weekly { days, week_start } => {
                        value.days = *days;
                        value.fields.insert(WeekStart, (week_start + 1).to_string());
                        Preset::Weekly
                    }
                    Pattern::Monthly { day, missing } => {
                        value.last = *missing == sillok_core::schedule::rule::Missing::LastValid;
                        value.fields.insert(MonthDay, day.to_string());
                        Preset::Monthly
                    }
                    Pattern::LastWeekday => Preset::LastWeekday,
                    Pattern::Yearly {
                        month,
                        day,
                        missing,
                    } => {
                        value.last = *missing == sillok_core::schedule::rule::Missing::LastValid;
                        value.fields.insert(MonthDay, day.to_string());
                        value.fields.insert(Month, month.to_string());
                        Preset::Yearly
                    }
                };
                (mode, u32::from(*every))
            }
            Cadence::Goal {
                target,
                period,
                reminders,
            } => {
                value.fields.insert(Target, target.to_string());
                value.fields.insert(Times, join(reminders));
                match period {
                    Period::Day => (Preset::DailyGoal, 1),
                    Period::Week { week_start } => {
                        value.fields.insert(WeekStart, (week_start + 1).to_string());
                        (Preset::WeeklyGoal, 1)
                    }
                }
            }
        };
        value.preset = preset;
        value.fields.insert(Step, step.to_string());
        value
    }
}

/// Editable local wall time is always unambiguous 24-hour input.
pub fn clock(value: Time) -> String {
    format!("{:02}:{:02}", value.hour(), value.minute())
}

/// Preserve order in the user-visible list.
fn join(times: &[Time]) -> String {
    times
        .iter()
        .copied()
        .map(clock)
        .collect::<Vec<_>>()
        .join(", ")
}
