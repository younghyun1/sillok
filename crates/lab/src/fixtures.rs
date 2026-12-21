//! Repeatable input distribution. Keys and operation IDs are fresh on every run.
//! The local probe signs a membership transition, but has neither credentials nor network access.

use crate::Result;
use jiff::{
    Timestamp,
    civil::{Date, Time},
};
use sillok::vault::{
    profile::Vault,
    replica::{advance::NextEpoch, sharing::Policy},
};
use sillok_core::{
    client::Mutation,
    policy::{Assignment, History, Role},
    schedule::rule::{Cadence, Pattern, Rule},
    task::{Change, Item, Kind, Plan, Reminder, Status},
};
use sillok_wire::{
    device::Device,
    directory::{Admission, Contact, Head},
    protocol::Cursor,
};
use uuid::Uuid;

pub const ZONE: &str = "America/Denver";
pub const DATE: Date = jiff::civil::date(2026, 12, 20);
pub const MARK: &str = "v3-private-needle-47f2";

/// The imported workload has many completed items and tied update times.
pub(super) fn archive(
    vault: &mut Vault,
    count: u32,
) -> Result<(Uuid, Uuid), sillok::error::SillokError> {
    let work = vault.work();
    for first in (0..count).step_by(96) {
        let changes = (first..(first + 96).min(count))
            .map(|n| Mutation {
                id: Uuid::now_v7(),
                change: Change::Save {
                    base: None,
                    item: Box::new(Item {
                        id: Uuid::now_v7(),
                        title: format!("Archive row {n:05}"),
                        kind: if n.is_multiple_of(61) {
                            Kind::Objective
                        } else {
                            Kind::Task
                        },
                        status: if n % 15 == 0 {
                            Status::Open
                        } else {
                            Status::Completed
                        },
                        note: Some(format!(
                            "Synthetic body {n:05}. {}",
                            "Local encrypted history. ".repeat(12)
                        )),
                        ..Item::default()
                    }),
                },
            })
            .collect();
        match vault.commit(work, changes, Timestamp::now()) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok((work, vault.personal()))
}

/// Prepare a service-backed archive even while signed out.
fn publish(v: &mut Vault, id: Uuid) -> Result<()> {
    let doc = match v.genesis(id) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let pin = match doc.pin() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match v.bind(Head {
        scope: doc.roster.scope,
        pin,
        role: Role::Owner,
        after: 0,
        since: 1,
        joined: 1,
        accepted: true,
        blocked: false,
        acknowledged: 0,
        cursor: Cursor {
            generation: Uuid::now_v7(),
            position: 0,
        },
    }) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Use the real transition and key validation path with two synthetic members.
fn share(v: &mut Vault, id: Uuid, now: Timestamp) -> Result<()> {
    let active = match v.pin(id) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(prior) = active else {
        return Err(anyhow::anyhow!("missing genesis"));
    };
    let signer = match v.worker_device() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let guest = match Device::generate(Uuid::now_v7()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let identity = guest.identity();
    let fingerprint = match identity.fingerprint() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let policy = Policy::Invite {
        contact: Contact {
            account: Uuid::now_v7(),
            identity,
        },
        fingerprint,
        role: Role::Editor,
        history: History::Current,
    };
    let intent = match v.change(id, policy, now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let signed = match intent.sign(&signer) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let rotation = match v.stage_change(signed) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let grant = rotation
        .grants
        .into_iter()
        .find(|g| g.invitation.device == signer.id);
    let data = Admission {
        membership: rotation.membership,
        grant,
        snapshot: rotation.snapshot,
        issuer: Contact {
            account: v.account(),
            identity: signer.identity(),
        },
    };
    let previous = match v.roster(prior.scope) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let next = match NextEpoch::verify(prior, &previous, data, v.account(), &signer) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match v.advance(next, now) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Half the rules are daily and half weekly. The signed-out queue cannot transmit.
pub fn schedules(vault: &mut Vault, reminders: bool) -> Result<Uuid> {
    let from = match "2025-12-19T07:00:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match vault.signing_in("https://127.0.0.1:9", true) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match publish(vault, vault.work()) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut selected = vault.personal();
    for index in 0..48 {
        let archive = match vault.add_archive(&format!("List {}", index + 1), true) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if index == 0 {
            selected = archive;
            match publish(vault, archive) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match share(vault, archive, Timestamp::now()) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        let mut operations = Vec::with_capacity(63);
        for n in (index..1000).step_by(48) {
            let time = match Time::new((6 + n % 16) as i8, ((n * 7) % 60) as i8, 0, 0) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let pattern = if n % 2 == 0 {
                Pattern::Daily
            } else {
                Pattern::Weekly {
                    days: 31,
                    week_start: 0,
                }
            };
            let rule = Rule::new(
                jiff::civil::date(2025, 12, 20).to_datetime(time),
                ZONE.into(),
                Cadence::Calendar {
                    every: 1,
                    pattern,
                    times: vec![time],
                },
            );
            let item = Uuid::now_v7();
            let plan = Plan {
                from,
                rule,
                assignment: Assignment::Anyone,
                follow_device: None,
                measure: None,
            };
            let row = Box::new(Item {
                id: item,
                title: format!("Routine {n} · 운동"),
                ..Item::default()
            });
            for change in [
                Change::Save {
                    base: None,
                    item: row,
                },
                Change::Schedule {
                    base: None,
                    item,
                    plan: Some(Box::new(plan)),
                },
                Change::Remind {
                    seen: Vec::new(),
                    base: None,
                    item,
                    settings: Reminder {
                        enabled: reminders,
                        ..Reminder::default()
                    },
                },
            ] {
                operations.push(Mutation {
                    id: Uuid::now_v7(),
                    change,
                });
            }
        }
        match vault.commit(archive, operations, from) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    match vault.forget_session() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(selected)
}
