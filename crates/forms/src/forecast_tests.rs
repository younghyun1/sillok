//! Match the alarm resolver through a clock gap, quiet hours and dense pages.
use super::forecast;
use jiff::{
    Timestamp,
    civil::{date, time},
};
use sillok_core::{
    schedule::rule::{Cadence, Hours, Pattern, Rule},
    task::Reminder,
};

#[test]
fn collapsed_times_keep_both_opportunities() -> Result<(), &'static str> {
    let rule = Rule::new(
        date(2026, 3, 8).at(2, 10, 0, 0),
        "America/Denver".into(),
        Cadence::Calendar {
            every: 1,
            pattern: Pattern::Daily,
            times: vec![time(2, 10, 0, 0), time(2, 20, 0, 0)],
        },
    );
    let reminder = Reminder {
        enabled: true,
        ..Reminder::default()
    };
    let week = match forecast(&rule, &reminder, Timestamp::UNIX_EPOCH) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let first = match week.days.first() {
        Some(day) => day,
        None => return Err("no forecast"),
    };
    assert_eq!(
        (first.slots, first.adjusted, first.alerts, first.grouped),
        (2, 2, 1, 1)
    );
    assert!(first.describe().contains("03:00"));
    Ok(())
}

#[test]
fn deferred_hours_share_a_deadline_without_materializing_all_minutes() -> Result<(), &'static str> {
    let rule = Rule::new(
        date(2026, 1, 1).at(0, 0, 0, 0),
        "UTC".into(),
        Cadence::Interval {
            minutes: 1,
            within: None,
        },
    );
    let reminder = Reminder {
        enabled: true,
        defer: true,
        quiet: Some(Hours {
            start: time(0, 0, 0, 0),
            end: time(2, 0, 0, 0),
        }),
        ..Reminder::default()
    };
    let week = match forecast(&rule, &reminder, Timestamp::UNIX_EPOCH) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(week.days.len(), 7);
    for day in week.days {
        assert_eq!(
            (day.slots, day.quiet, day.alerts, day.grouped),
            (1440, 120, 1320, 120)
        );
        assert_eq!(day.samples.len(), 3);
    }
    Ok(())
}
