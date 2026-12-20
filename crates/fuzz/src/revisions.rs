//! Random order, duplicate and conflicting corrections of one opportunity.
#![cfg_attr(fuzzing, no_main)]
use jiff::{Timestamp, civil::date};
use sillok_core::{
    action::{Action, Outcome, replay},
    schedule::{
        rule::{Cadence, Rule},
        slot::SlotKey,
    },
};
use uuid::Uuid;

/// Idempotent retries and arrival order cannot change the winner, amount or
/// count. Unknown targets and correction chains may fail validation.
#[derive_fuzztest::fuzztest]
fn revisions(ops: Vec<(u8, u8, u16)>, cut: u8) {
    let rule = Rule::new(
        date(2028, 11, 5).at(1, 30, 0, 0),
        "America/Denver".into(),
        Cadence::Once,
    );
    let slot = match rule.first() {
        Ok(value) => value,
        Err(_) => return,
    };
    let key = SlotKey {
        archive: Uuid::from_u128(1),
        series: Uuid::from_u128(2),
        revision: Uuid::from_u128(3),
        nominal: slot.nominal,
        member: None,
    };
    let actor = Uuid::from_u128(4);
    let mut actions = Vec::new();
    for (i, (kind, prior, amount)) in ops.into_iter().take(256).enumerate() {
        let outcome = match kind % 4 {
            0 => Outcome::Done {
                amount: u32::from(amount) + 1,
            },
            1 => Outcome::Skip,
            2 => Outcome::Snooze {
                until: Timestamp::UNIX_EPOCH,
            },
            _ => Outcome::Undo,
        };
        let supersedes = if prior == 0 || i == 0 {
            None
        } else {
            Some(Uuid::from_u128((usize::from(prior) % i) as u128 + 10))
        };
        actions.push(Action {
            id: Uuid::from_u128(i as u128 + 10),
            key,
            slot,
            actor,
            at: slot.when,
            outcome,
            supersedes,
        });
    }
    let expected = replay(&actions, actor);
    let split = usize::from(cut).min(actions.len());
    actions.extend_from_within(0..split);
    actions.rotate_left(split);
    actions.reverse();
    match expected {
        Ok(result) => assert!(matches!(replay(&actions,actor),Ok(other) if other==result)),
        Err(_) => assert!(replay(&actions, actor).is_err()),
    }
}
