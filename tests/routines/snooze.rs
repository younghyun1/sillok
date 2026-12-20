//! The next nominal opportunity or a pending schedule revision constrains every snooze surface.
use super::{Change, Error, Mutation, Outcome, SignedDuration, Timestamp, Uuid, setup};

#[test]
fn default_delay_stops_at_the_next_hourly_occurrence() -> Result<(), Error> {
    let temp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let start = match "2026-03-04T07:59:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mut vault, _, slot) = match setup(&temp.path().join("delay"), start) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let now = match slot.slot.when.checked_add(SignedDuration::from_mins(56)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let next = match slot.slot.when.checked_add(SignedDuration::from_hours(1)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let options = match vault.snooze_bounds(&slot, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(options.constrained);
    assert_eq!(options.through, next);
    for minutes in [5, 10, 30] {
        let preset = match options.preset(minutes) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(preset, next);
    }
    let too_late = match next.checked_add(SignedDuration::from_mins(1)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(
        vault
            .act(
                Uuid::now_v7(),
                slot,
                Outcome::Snooze { until: too_late },
                None,
                now
            )
            .is_err()
    );
    match vault.act(
        Uuid::now_v7(),
        slot,
        Outcome::Snooze { until: next },
        None,
        now,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(vault.snooze_bounds(&slot, next).is_err());
    Ok(())
}

#[test]
fn picker_cannot_override_a_schedule_edited_while_open() -> Result<(), Error> {
    let temp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let start = match "2026-03-04T07:59:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mut vault, key, slot) = match setup(&temp.path().join("delay"), start) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let now = slot.slot.when;
    let options = match vault.snooze_bounds(&slot, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let proposal = match options.preset(30) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let prior = match vault.detail(key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(mut plan) = prior.plan else {
        return Err(Error::invalid("plan", "missing fixture"));
    };
    let boundary = match now.checked_add(SignedDuration::from_mins(12)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    plan.from = boundary;
    match vault.commit(
        key.archive,
        vec![Mutation {
            id: Uuid::now_v7(),
            change: Change::Schedule {
                base: Some(slot.key.revision),
                item: key.item,
                plan: Some(plan.into()),
            },
        }],
        now,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let updated = match vault.snooze_bounds(&slot, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(updated.through, boundary);
    assert!(
        vault
            .act(
                Uuid::now_v7(),
                slot,
                Outcome::Snooze { until: proposal },
                None,
                now
            )
            .is_err()
    );
    match vault.act(Uuid::now_v7(), slot, Outcome::Skip, None, now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(
        vault
            .act(Uuid::now_v7(), slot, Outcome::Done { amount: 1 }, None, now)
            .is_err()
    );
    Ok(())
}
