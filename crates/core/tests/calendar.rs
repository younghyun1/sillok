//! Civil time and recurrence examples with fixed, independent expected instants.
use jiff::{
    Timestamp,
    civil::{date, time},
    tz::TimeZone,
};
use sillok_core::{
    Result,
    schedule::{
        clock::resolve,
        expand::Window,
        rule::{Cadence, Exception, Missing, Pattern, Rule, WEEKDAYS},
        slot::{Anchor, Nominal},
    },
};
use uuid::Uuid;

/// These transitions are not all a whole number of hours.
#[test]
fn adjusted_wall_times() -> Result<()> {
    for (name, wall, utc) in [
        (
            "America/Denver",
            date(2026, 3, 8).at(2, 30, 0, 0),
            "2026-03-08T09:00:00Z",
        ),
        (
            "America/Denver",
            date(2026, 11, 1).at(1, 30, 0, 0),
            "2026-11-01T07:30:00Z",
        ),
        (
            "Australia/Lord_Howe",
            date(2026, 10, 4).at(2, 15, 0, 0),
            "2026-10-03T15:30:00Z",
        ),
        (
            "Pacific/Apia",
            date(2011, 12, 30).at(8, 0, 0, 0),
            "2011-12-30T10:00:00Z",
        ),
    ] {
        let zone = match TimeZone::get(name) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let (when, adjusted) = match resolve(&zone, wall) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(adjusted);
        assert_eq!(when.to_string(), utc);
    }
    Ok(())
}

/// End-exclusive windows cannot double-count the first hour of the next day.
#[test]
fn local_hours_and_exceptions() -> Result<()> {
    let start = date(2026, 3, 9).at(9, 0, 0, 0);
    let mut rule = Rule::new(
        start,
        "UTC".into(),
        Cadence::Local {
            minutes: 60,
            days: WEEKDAYS,
            end: time(17, 0, 0, 0),
        },
    );
    let key = Nominal::Wall(start);
    rule.exceptions.push(Exception {
        original: key,
        moved_to: Some(start.date().at(9, 30, 0, 0)),
    });
    rule.exceptions.push(Exception {
        original: Nominal::Wall(start.date().at(10, 0, 0, 0)),
        moved_to: None,
    });
    rule.count = Some(9);
    let results = match rule.upcoming(Timestamp::UNIX_EPOCH, Timestamp::MAX, None, 512) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(results.len(), 9);
    assert_eq!(results[0].nominal, key);
    assert!(results[0].moved && results[1].skipped);
    assert_eq!(results[7].wall.hour(), 16);
    assert_eq!(results[8].wall, date(2026, 3, 10).at(9, 0, 0, 0));
    match rule.verify(&results[0], None) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

#[test]
fn short_months_do_not_reset_day_of_month() -> Result<()> {
    for (missing, expected) in [
        (Missing::LastValid, vec![31, 28, 31]),
        (Missing::Skip, vec![31, 31, 31]),
    ] {
        let rule = Rule::new(
            date(2026, 1, 31).at(8, 0, 0, 0),
            "UTC".into(),
            Cadence::Calendar {
                every: 1,
                pattern: Pattern::Monthly { day: 31, missing },
                times: vec![time(8, 0, 0, 0)],
            },
        );
        let results = match rule.upcoming(Timestamp::UNIX_EPOCH, Timestamp::MAX, None, 3) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(
            results.iter().map(|s| s.wall.day()).collect::<Vec<_>>(),
            expected
        );
    }
    Ok(())
}

#[test]
fn completion_anchor_and_elapsed_paging() -> Result<()> {
    let mut rule = Rule::new(
        date(2026, 3, 8).at(1, 0, 0, 0),
        "America/Denver".into(),
        Cadence::After { minutes: 60 },
    );
    let first = match rule.first() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let anchor = Anchor {
        action: Uuid::from_u128(42),
        at: first.when,
        closed: 1,
    };
    let next = match rule.upcoming(first.when, Timestamp::MAX, Some(anchor), 10) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].nominal, Nominal::After(Some(anchor.action)));
    assert_eq!(next[0].wall.hour(), 3);
    rule.cadence = Cadence::Interval {
        minutes: 1,
        within: None,
    };
    let mut reader = match rule.expand(Window {
        from: first.when,
        until: Timestamp::MAX,
        anchor: None,
    }) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(reader.page(513).is_err());
    let page = match reader.page(512) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let more = match reader.page(1) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(page.len(), 512);
    assert_eq!(more[0].nominal, Nominal::Ordinal(512));
    Ok(())
}

#[test]
fn unreachable_and_malformed_schedules_fail() {
    for cadence in [
        Cadence::Interval {
            minutes: 0,
            within: None,
        },
        Cadence::Local {
            days: 0,
            minutes: 10,
            end: time(12, 0, 0, 0),
        },
        Cadence::Calendar {
            every: 1,
            pattern: Pattern::Daily,
            times: vec![],
        },
        Cadence::Calendar {
            every: 12,
            pattern: Pattern::Monthly {
                day: 31,
                missing: Missing::Skip,
            },
            times: vec![time(8, 0, 0, 0)],
        },
    ] {
        let rule = Rule::new(date(2026, 2, 1).at(8, 0, 0, 0), "UTC".into(), cadence);
        assert!(rule.first().is_err());
    }
}
