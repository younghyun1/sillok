//! Compact rule descriptions shared by inspector and timeline clients.
use super::rule::{Cadence, Pattern, Period, Rule};

/// Summarize the cadence separately from its time zone and active hours.
pub fn cadence(rule: &Rule) -> String {
    match &rule.cadence {
        Cadence::Once => "One time".into(),
        Cadence::Interval { minutes, .. } => format!("Every {minutes} elapsed minutes"),
        Cadence::Local { minutes, .. } => format!("Every {minutes} minutes during local hours"),
        Cadence::After { minutes } => format!("{minutes} minutes after completion"),
        Cadence::Goal { target, period, .. } => format!(
            "{target} per {}",
            match period {
                Period::Day => "day",
                Period::Week { .. } => "week",
            }
        ),
        Cadence::Calendar { every, pattern, .. } => {
            let unit = match pattern {
                Pattern::Daily => "day",
                Pattern::Weekly { .. } => "week",
                Pattern::Monthly { .. } | Pattern::LastWeekday => "month",
                Pattern::Yearly { .. } => "year",
            };
            if *every == 1 {
                format!("Every {unit}")
            } else {
                format!("Every {every} {unit}s")
            }
        }
    }
}
