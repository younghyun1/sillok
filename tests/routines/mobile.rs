//! A background wake may repeat, race another phone, or arrive after a local change.
use super::{Error, Timestamp, setup};
use sillok::vault::delivery::Click;

#[test]
fn rolling_alarms_are_stable_and_consumed_once() -> Result<(), Error> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let now = match "2026-03-04T07:58:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mut vault, key, slot) = match setup(&tmp.path().join("store.db"), now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(vault.horizon(now, 49).is_err());
    let result = match vault.horizon(now, 3) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(result.limited);
    let handles: Vec<_> = result.upcoming.iter().map(|v| v.handle).collect();
    assert_eq!(handles.len(), 3);
    use sillok::local::api::{Reply, Request};
    let reply = match vault.handle(Request::Detail(key), now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Reply::Detail(pending) = reply else {
        return Err(sillok::local::api::unexpected());
    };
    assert!(
        pending
            .explanation
            .iter()
            .any(|line| line.contains("60 elapsed minutes") && line.contains("UTC"))
    );
    assert!(
        pending
            .explanation
            .iter()
            .all(|line| !line.contains("Registered with this device"))
    );
    match vault.scheduled(&handles, &[]) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let reply = match vault.handle(Request::Detail(key), now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Reply::Detail(confirmed) = reply else {
        return Err(sillok::local::api::unexpected());
    };
    assert!(
        confirmed
            .explanation
            .iter()
            .any(|line| line.contains("Registered with this device"))
    );
    for handle in &handles {
        let raw = handle.to_string();
        assert!(
            confirmed
                .explanation
                .iter()
                .all(|line| !line.contains(&raw))
        );
    }
    let again = match vault.horizon(now, 3) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(
        again
            .upcoming
            .iter()
            .map(|v| v.handle)
            .eq(handles.iter().copied())
    );
    let [first, second, _] = handles[..] else {
        return Err(sillok_core::Error::Limit.into());
    };
    assert!(vault.click(first, Click::Done, now).is_err());
    match vault.click(first, Click::Done, slot.slot.when) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(vault.click(first, Click::Done, slot.slot.when).is_err());
    let next = match vault.horizon(slot.slot.when, 3) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(next.upcoming.first().map(|v| v.handle), Some(second));
    match vault.mute(key, true, slot.slot.when) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let muted = match vault.horizon(slot.slot.when, 3) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(muted.upcoming.is_empty());
    assert!(muted.cancel.contains(&second));
    match vault.scheduled(&[], &muted.cancel) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let last = match vault.horizon(slot.slot.when, 3) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(last.cancel.is_empty());
    Ok(())
}
#[test]
fn visible_tab_keeps_one_handle_until_an_action_or_expiry() -> Result<(), Error> {
    let tmp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let now = match "2026-03-04T07:58:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mut vault, _, slot) = match setup(&tmp.path().join("store.db"), now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let early = match vault.foreground(now) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let due = slot.slot.when;
    assert!(early.alerts.is_empty());
    assert_eq!(early.wake, Some(due.as_millisecond()));
    let pending = match vault.foreground(due) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let [alert] = pending.alerts.as_slice() else {
        return Err(sillok_core::Error::Reference.into());
    };
    assert_eq!(alert.title.as_deref(), Some("Water"));
    let resumed = match vault.foreground(due) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(resumed.alerts.first().map(|a| a.handle), Some(alert.handle));
    match vault.click(alert.handle, Click::Dismiss, due) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let dismissed = match vault.foreground(due) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(dismissed.alerts.is_empty());
    assert!(
        dismissed
            .wake
            .is_some_and(|next| next > due.as_millisecond())
    );
    assert!(vault.click(alert.handle, Click::Done, due).is_err());
    Ok(())
}
