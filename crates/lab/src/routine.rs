//! Same occurrence identity on two devices with a past-due default notification.

use crate::{Result, installation::Installation};
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use sillok::local::api::{Reply, Request};
use sillok_core::{
    client::{Mutation, Occasion, Ref},
    policy::Assignment,
    schedule::{
        rule::{Cadence, Rule},
        slot::SlotKey,
    },
    task::{Change, Item, Plan, Reminder},
};
use uuid::Uuid;

pub async fn create(owner: &Installation) -> Result<(Ref, Occasion)> {
    let reply = match owner
        .client
        .request(Request::Archive {
            name: "Shared routines".into(),
            shared: true,
        })
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Reply::Archive(archive) = reply else {
        return Err(anyhow::anyhow!("missing new archive ID"));
    };
    let (request, key, occasion) = match schedule(archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match owner.client.request(request).await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok((key, occasion))
}

/// Produce an immediately due interval with one active slot for an independent trial.
pub fn schedule(archive: Uuid) -> Result<(Request, Ref, Occasion)> {
    let item = Uuid::now_v7();
    let revision = Uuid::now_v7();
    let from = match Timestamp::now().checked_sub(SignedDuration::from_mins(3)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let start = TimeZone::UTC.to_datetime(from).date().at(
        TimeZone::UTC.to_datetime(from).hour(),
        TimeZone::UTC.to_datetime(from).minute(),
        0,
        0,
    );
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
    let earlier = match from.checked_sub(SignedDuration::from_mins(2)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let plan = Plan {
        rule,
        from: earlier,
        assignment: Assignment::Anyone,
        measure: None,
        follow_device: None,
    };
    let mutations = vec![
        Mutation {
            id: Uuid::now_v7(),
            change: Change::Save {
                base: None,
                item: Box::new(Item {
                    id: item,
                    title: "Water the seedlings".into(),
                    ..Default::default()
                }),
            },
        },
        Mutation {
            id: revision,
            change: Change::Schedule {
                item,
                base: None,
                plan: Some(Box::new(plan)),
            },
        },
        Mutation {
            id: Uuid::now_v7(),
            change: Change::Remind {
                seen: Vec::new(),
                item,
                base: None,
                settings: Reminder {
                    enabled: true,
                    ..Default::default()
                },
            },
        },
    ];
    let key = SlotKey {
        archive,
        series: item,
        revision,
        nominal: slot.nominal,
        member: None,
    };
    let occasion = Occasion {
        amount: 1,
        key,
        slot,
        outcome: None,
        action: None,
        actor: None,
        actual: None,
        eligible: true,
    };
    Ok((
        Request::Save { archive, mutations },
        Ref { archive, item },
        occasion,
    ))
}
