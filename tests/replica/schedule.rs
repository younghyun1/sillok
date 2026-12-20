//! Reconciliation must preserve pending local work, receipts and withdrawal barriers.
use super::{
    archive::{Result, profile, publish},
    delivery::edit,
};
use jiff::Timestamp;
use sillok::vault::{
    profile::Vault,
    replica::{outbox::Route, schedule::Work},
};
use sillok_core::{client::Ref, policy::Role};
use sillok_wire::directory::Head;
use uuid::Uuid;

fn create(vault: &mut Vault, n: usize) -> Result<Head> {
    let archive = match vault.add_archive(&format!("Scoped archive {n}"), true) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let pin = match publish(vault, archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Head {
        scope: pin.scope,
        cursor: pin.cursor,
        pin: pin.pin,
        role: pin.role,
        after: 0,
        since: 1,
        joined: 1,
        accepted: true,
        acknowledged: 0,
        blocked: false,
    })
}

/// A fully matching head is skippable only while both queues and prior errors are empty.
#[test]
fn classify_work_before_and_after_edits_and_revocation() -> Result<()> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut vault = match profile(&dir.path().join("schedule"), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut heads = Vec::new();
    for n in 0..10 {
        match create(&mut vault, n) {
            Ok(value) => heads.push(value),
            Err(error) => return Err(error),
        }
    }
    let now = Timestamp::now();
    // An invalid partial list must not withdraw the nine omitted archives.
    assert!(vault.sync_plan(&[heads[0], heads[0]], now).is_err());
    let before = match vault.sync_plan(&heads, now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(before.len(), heads.len());
    assert!(before.iter().all(|s| matches!(s.work, Work::Current(_))));
    let key = Ref {
        archive: heads[1].scope.archive,
        item: Uuid::now_v7(),
    };
    match edit(&mut vault, key, None, "Upload me") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    heads[2].cursor.position += 1;
    heads[3].pin[0] ^= 1;
    heads[4].scope.epoch += 1;
    heads[5].cursor.generation = Uuid::now_v7();
    heads[6].role = Role::Participant;
    heads[7].blocked = true;
    heads[8].accepted = false;
    match vault.sync_error(heads[9].scope.archive, Route::Service, Some("held")) {
        Ok(()) => {}
        Err(error) => return Err(error.into()),
    }
    let plan = match vault.sync_plan(&heads, now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert_eq!(plan.len(), heads.len());
    assert!(matches!(plan[0].work, Work::Current(_)));
    assert!(matches!(plan[1].work, Work::Transfer(_)));
    assert!(matches!(plan[2].work, Work::Transfer(_)));
    assert!(plan[3..].iter().all(|s| matches!(s.work, Work::Inspect)));
    match vault.sync_plan(&heads[1..], now) {
        Ok(plan) => assert_eq!(plan.len(), heads.len() - 1),
        Err(error) => return Err(error.into()),
    }
    // A later stale inventory cannot silently undo a withdrawal.
    match vault.sync_plan(&heads, now) {
        Ok(plan) => assert!(
            plan.iter()
                .all(|s| s.head.scope.archive != heads[0].scope.archive)
        ),
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Model the previous writer calls up to, but excluding, actual network work.
/// Execute both schedules on the same SQLCipher tables without thread handoffs.
fn per_archive(vault: &mut Vault, heads: &[Head], now: Timestamp) -> Result<usize> {
    match sillok_wire::directory::validate(heads) {
        Ok(()) => {}
        Err(error) => return Err(error.into()),
    }
    let streams: Vec<_> = heads.iter().map(|h| h.scope.stream).collect();
    let held = match vault.reconcile(&streams, now) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut pending = 0;
    for head in heads {
        let id = head.scope.archive;
        if held.contains(&id) {
            continue;
        }
        let pin = match vault.pin(id) {
            Ok(Some(value)) => value,
            Ok(None) => return Err("lost binding".into()),
            Err(error) => return Err(error.into()),
        };
        if pin.cursor != head.cursor {
            pending += 1;
            continue;
        }
        match vault.forward(id, pin.cursor.generation) {
            Ok(None) => {}
            Ok(Some(_)) => return Err("unexpected forwarding".into()),
            Err(error) => return Err(error.into()),
        }
        match vault.outgoing(id, Route::Service) {
            Ok(None) => {}
            Ok(Some(_)) => return Err("unexpected local event".into()),
            Err(error) => return Err(error.into()),
        }
        match vault.sync_error(id, Route::Service, None) {
            Ok(()) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(pending)
}

/// Measure a live invalidation on one archive among many. Alternate order
/// so both strategies share the same warm database and statement cache.
#[test]
#[ignore = "explicit encrypted directory timing probe"]
fn directory_cost_per_hint() -> Result<()> {
    use std::time::Instant;
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut vault = match profile(&dir.path().join("measure"), None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut heads = Vec::new();
    let now = Timestamp::now();
    for size in [1, 16, 64] {
        while heads.len() < size {
            match create(&mut vault, heads.len()) {
                Ok(value) => heads.push(value),
                Err(error) => return Err(error),
            }
        }
        heads[0].cursor.position = 1;
        let mut timing = [Vec::with_capacity(100), Vec::with_capacity(100)];
        for i in 0..102 {
            for mode in [i % 2, 1 - i % 2] {
                let start = Instant::now();
                let pending = if mode == 0 {
                    match per_archive(&mut vault, &heads, now) {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    }
                } else {
                    let plan = match vault.sync_plan(&heads, now) {
                        Ok(value) => value,
                        Err(error) => return Err(error.into()),
                    };
                    plan.iter()
                        .filter(|s| !matches!(s.work, Work::Current(_)))
                        .count()
                };
                let elapsed = start.elapsed().as_nanos();
                assert_eq!(pending, 1);
                if i >= 2 {
                    timing[mode].push(elapsed);
                }
            }
        }
        for (mode, mut samples) in ["per_archive", "planned"].into_iter().zip(timing) {
            samples.sort_unstable();
            println!(
                "archives={size} mode={mode} p50_ns={} p95_ns={}",
                samples[49], samples[94]
            );
        }
    }
    Ok(())
}
