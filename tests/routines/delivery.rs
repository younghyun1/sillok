//! Late wakeups must never cause several visible alarms for one series.
use super::{Error, PASSWORD, SignedDuration, Timestamp, Vault, setup};
#[test]
fn only_the_latest_due_alert_is_claimed_and_a_click_cannot_repeat() -> Result<(), Error> {
    use sillok::vault::delivery::Click;
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let now = match "2026-03-04T07:58:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = tmp.path().join("clock.db");
    let (mut vault, key, slot) = match setup(&path, now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let next = match vault.wake_at() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(next, Some(slot.slot.when.as_millisecond()));
    let first = match vault.claim(now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(first.is_none());
    drop(vault);
    let mut vault = match Vault::unlock(&path, PASSWORD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let noon = match "2026-03-04T12:00:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let value = match vault.claim(noon) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let alarm = match value {
        Some(v) => v,
        None => return Err(Error::operation("missing", "expected coalesced alert")),
    };
    assert_eq!(alarm.fire, noon.as_millisecond());
    match vault.submitted(alarm.handle, Some("first"), noon) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let repeat = match vault.claim(noon) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(repeat.is_none());
    match vault.click(alarm.handle, Click::Snooze, noon) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(vault.click(alarm.handle, Click::Skip, noon).is_err());
    let later = match noon.checked_add(SignedDuration::from_mins(10)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let value = match vault.claim(later) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let again = match value {
        Some(v) => v,
        None => return Err(Error::operation("missing", "expected snoozed alert")),
    };
    match vault.submitted(again.handle, Some("second"), later) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match vault.mute(key, true, later) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(vault.click(again.handle, Click::Done, later).is_err());
    let cancellations = match vault.cancellations() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(cancellations.iter().any(|c| c.handle == again.handle));
    let none = match vault.wake_at() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(none, None);
    Ok(())
}
/// A summary cannot be used as a bulk check-in. Even after restart, it survives until the last action.
#[test]
fn late_series_share_one_non_actionable_banner() -> Result<(), Error> {
    use sillok::{local::api::Request, vault::delivery::Click};
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = tmp.path().join("late.db");
    let start = match "2026-03-04T07:58:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let later = match "2026-03-04T12:07:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mut vault, _, _) = match setup(&path, start) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match super::create(&mut vault, start) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match super::create(&mut vault, start) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let first = match vault.claim_desktop(later) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(group) = first else {
        return Err(Error::operation("missing", "expected summary"));
    };
    assert!(group.review && group.sensitive && !group.strong);
    assert!(vault.click(group.handle, Click::Done, later).is_err());
    let ack = match vault.submitted(group.handle, Some("opaque"), later) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(ack);
    drop(vault);
    let mut vault = match Vault::unlock(&path, PASSWORD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for _ in 0..3 {
        let next = match vault.claim_desktop(later) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(next.is_none());
    }
    let prompts = match vault.reminders(later) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(prompts.len(), 3);
    for (i, entry) in prompts.iter().enumerate() {
        let handle = entry.handle;
        match vault.handle(
            Request::Resolve {
                handle,
                click: Click::Skip,
            },
            later,
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        assert!(vault.click(handle, Click::Done, later).is_err());
        let remaining = match vault.reminders(later) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(remaining.len(), 2 - i);
        let cancel = match vault.cancellations() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(cancel.iter().any(|c| c.handle == group.handle), i == 2);
        for entry in cancel {
            match vault.withdrawn(entry.handle) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
    }
    let on_time = match "2026-03-04T13:00:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let next = match vault.claim_desktop(on_time) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(next.is_some_and(|alert| !alert.review));
    Ok(())
}
