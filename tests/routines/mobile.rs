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
    match vault.scheduled(&handles, &[]) {
        Ok(_) => {}
        Err(error) => return Err(error),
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
