//! A shared routine can belong to the household or to each individual, independent of device count.
use super::watering::routine;
use super::{
    archive::{Result, profile, publish},
    delivery::{apply, upload},
    enrollment::invite,
};
use jiff::{SignedDuration, Timestamp};
use sillok::{local::network::Kind, vault::delivery::Click};
use sillok_core::{
    action::Outcome,
    policy::{Assignment, History},
};
use uuid::Uuid;

#[test]
fn each_blocks_prior_slots_and_keeps_a_peers_alarm() -> Result<()> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut a = match profile(&tmp.path().join("a"), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut b = match profile(&tmp.path().join("b"), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let archive = match a.add_archive("Household", true) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut prior = match routine(&mut a, archive, Assignment::Each) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match publish(&mut a, archive) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let past = match upload(&mut a, archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match invite(&mut a, &mut b, archive, History::Full, Kind::Shared) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match apply(&mut b, archive, &past) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    prior.key.member = Some(b.account());
    let now = Timestamp::now();
    assert!(
        b.act(
            Uuid::now_v7(),
            prior,
            Outcome::Done { amount: 1 },
            None,
            now
        )
        .is_err()
    );
    let previous = match b.claim(now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(previous.is_none());
    let next = match prior.slot.when.checked_add(SignedDuration::from_hours(1)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let first = match a.claim(next) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(home) = first else {
        return Err("owner alarm absent".into());
    };
    match a.submitted(home.handle, Some("test-owner"), next) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let second = match b.claim(next) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(guest) = second else {
        return Err("participant alarm absent".into());
    };
    match b.click(guest.handle, Click::Done, next) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let action = match upload(&mut b, archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match apply(&mut a, archive, &action) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let active = match a.may_present(home.handle, next) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(active);
    match a.click(home.handle, Click::Done, next) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

#[test]
fn current_includes_an_open_collective_slot_but_not_another_members_snooze() -> Result<()> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut a = match profile(&tmp.path().join("a"), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut b = match profile(&tmp.path().join("b"), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let archive = match a.add_archive("Household", true) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let occasion = match routine(&mut a, archive, Assignment::Anyone) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match publish(&mut a, archive) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match upload(&mut a, archive) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match invite(&mut a, &mut b, archive, History::Current, Kind::Shared) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let now = Timestamp::now();
    let claimed = match a.claim(now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(alert) = claimed else {
        return Err("owner alarm absent".into());
    };
    match a.submitted(alert.handle, Some("test-owner"), now) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let until = match now.checked_add(SignedDuration::from_mins(5)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match b.act(
        Uuid::now_v7(),
        occasion,
        Outcome::Snooze { until },
        None,
        now,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let snooze = match upload(&mut b, archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match apply(&mut a, archive, &snooze) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let before = match a.may_present(alert.handle, now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(before);
    match b.act(Uuid::now_v7(), occasion, Outcome::Skip, None, now) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let skipped = match upload(&mut b, archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match apply(&mut a, archive, &skipped) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let after = match a.may_present(alert.handle, now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(!after);
    assert!(a.click(alert.handle, Click::Done, now).is_err());
    Ok(())
}
