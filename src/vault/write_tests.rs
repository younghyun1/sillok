//! Timestamp ordering under clock skew.
use crate::domain::time::Timestamp;
use crate::storage::sqlite::writes::next_recorded_at;

#[test]
fn recorded_at_stays_above_the_record() {
    let past = Timestamp::from_millis(1_000);
    let future = Timestamp::from_millis(Timestamp::now().as_millis() + 60_000);
    assert!(next_recorded_at(past, None) >= Timestamp::now().max(past));
    assert_eq!(
        next_recorded_at(past, Some(future)).as_millis(),
        future.as_millis() + 1
    );
}
