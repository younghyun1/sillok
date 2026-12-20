//! Shared alarm fixture for independent membership tests.
use super::archive::Result;
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use sillok::vault::profile::Vault;
use sillok_core::{
    client::{Mutation, Occasion},
    policy::Assignment,
    schedule::{
        rule::{Cadence, Rule},
        slot::SlotKey,
    },
    task::{Change, Item, Plan, Reminder},
};
use uuid::Uuid;
/// The first hourly slot predates the invitation. The second is after admission.
pub fn routine(a: &mut Vault, archive: Uuid, assignment: Assignment) -> Result<Occasion> {
    let item = Uuid::now_v7();
    let revision = Uuid::now_v7();
    let now = Timestamp::now();
    let past = match now.checked_sub(SignedDuration::from_mins(3)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let wall = TimeZone::UTC.to_datetime(past);
    let start = wall.date().at(wall.hour(), wall.minute(), 0, 0);
    let rule = Rule::new(
        start,
        "UTC".into(),
        Cadence::Interval {
            minutes: 60,
            within: None,
        },
    );
    let slot = match rule.first() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let plan = Plan {
        rule,
        assignment,
        measure: None,
        from: slot.when,
        follow_device: None,
    };
    let mutations = vec![
        Mutation {
            id: Uuid::now_v7(),
            change: Change::Save {
                base: None,
                item: Box::new(Item {
                    id: item,
                    title: "Daily watering".into(),
                    ..Default::default()
                }),
            },
        },
        Mutation {
            id: revision,
            change: Change::Schedule {
                base: None,
                item,
                plan: Some(Box::new(plan)),
            },
        },
        Mutation {
            id: Uuid::now_v7(),
            change: Change::Remind {
                seen: Vec::new(),
                base: None,
                item,
                settings: Reminder {
                    enabled: true,
                    ..Default::default()
                },
            },
        },
    ];
    match a.commit(archive, mutations, now) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let key = SlotKey {
        archive,
        series: item,
        revision,
        nominal: slot.nominal,
        member: None,
    };
    Ok(Occasion {
        amount: 1,
        key,
        slot,
        action: None,
        actor: None,
        actual: None,
        eligible: true,
        outcome: None,
    })
}
