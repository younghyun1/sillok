//! Reach invalid and valid rules without depending on a serialized corpus.
#![cfg_attr(fuzzing, no_main)]
use jiff::{
    SignedDuration,
    civil::{Date, Time},
};
use sillok_core::schedule::{
    clock,
    rule::{Cadence, Pattern, Rule},
};

/// Every proposed occurrence must verify under its own immutable rule.
#[derive_fuzztest::fuzztest]
fn recurrence(day: u16, time: u16, step: u16, kind: u8, flags: u8) {
    let start = match Date::new(2000, 1, 1) {
        Ok(value) => value,
        Err(_) => return,
    };
    let date = match start.checked_add(SignedDuration::from_hours(i64::from(day) * 24)) {
        Ok(value) => value,
        Err(_) => return,
    };
    let time = match Time::new(((time / 60) % 24) as i8, (time % 60) as i8, 0, 0) {
        Ok(value) => value,
        Err(_) => return,
    };
    let zone = match flags % 4 {
        0 => "America/Denver",
        1 => "Australia/Lord_Howe",
        2 => "Pacific/Apia",
        _ => "UTC",
    };
    let minutes = u32::from(step);
    let cadence = match kind % 5 {
        0 => Cadence::Interval {
            minutes,
            within: None,
        },
        1 => Cadence::After { minutes },
        2 => Cadence::Calendar {
            every: step,
            pattern: Pattern::Weekly {
                days: flags,
                week_start: kind % 8,
            },
            times: vec![time],
        },
        3 => Cadence::Calendar {
            every: step,
            pattern: Pattern::LastWeekday,
            times: vec![time],
        },
        _ => Cadence::Once,
    };
    let rule = Rule::new(date.to_datetime(time), zone.into(), cadence);
    let zone = match rule.validate() {
        Ok(zone) => zone,
        Err(_) => return,
    };
    let (from, _) = match clock::resolve(&zone, rule.start) {
        Ok(value) => value,
        Err(_) => return,
    };
    let until = match from.checked_add(SignedDuration::from_hours(24 * 370)) {
        Ok(value) => value,
        Err(_) => return,
    };
    let slots = match rule.upcoming(from, until, None, 16) {
        Ok(values) => values,
        Err(_) => return,
    };
    assert!(slots.len() <= 16);
    assert!(slots.windows(2).all(|pair| pair[0].when <= pair[1].when));
    for slot in &slots {
        assert!(slot.when >= from && slot.when < until);
        assert!(rule.verify(slot, None).is_ok());
    }
}
