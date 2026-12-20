//! End-to-end membership, notification cancellation and revocation across both live protocols.

use crate::{Result, auth, installation::Installation, routine, server::Lab};
use jiff::Timestamp;
use sillok::local::{
    api::Request,
    network::{Control, Kind, Response},
};
use sillok_core::{
    action::Outcome,
    policy::{History, Role},
};
use sillok_wire::transfer::Range;
use uuid::Uuid;

/// A simulated platform ID exercises the actual delivery state machine without an OS notification.
pub async fn run(lab: &Lab, git_backup: Option<std::path::PathBuf>) -> Result<()> {
    let group = match auth::handshake(lab).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let code = match lab.bootstrap().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match auth::reject_weak(lab, &code).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let a = match Installation::new(lab, "a", code, false).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match auth::inputs(lab, &a.access).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let owner = lab.relay.user(&a.access);
    let code = match owner.invite_account(Some("lab-b")).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let b = match Installation::new(lab, "b", code, true).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let guest = lab.relay.user(&b.access);
    let (key, occurrence) = match routine::create(&a).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let archive = key.archive;
    let published = match a.control(Control::Publish { archive }).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Response::Published { scope, .. } = published else {
        return Err(anyhow::anyhow!("archive missing"));
    };
    match a.caught_up(archive, 1, 3).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let inventory = match owner.heads().await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let [head] = inventory.as_slice() else {
        return Err(anyhow::anyhow!("unexpected inventory"));
    };
    let visible = match guest.heads().await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !visible.is_empty() {
        return Err(anyhow::anyhow!("cross-tenant stream discovery"));
    }
    let range = Range {
        generation: head.cursor.generation,
        after: 0,
        through: None,
    };
    match owner.page(scope.stream, range).await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match owner.page(scope.stream, range).await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    if guest.page(scope.stream, range).await.is_ok() {
        return Err(anyhow::anyhow!("cross-tenant read"));
    }
    let invitation = match a
        .control(Control::Invite {
            archive,
            address: b.address,
            fingerprint: b.fingerprint.clone(),
            role: Role::Participant,
            history: History::Current,
        })
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Response::Published { scope, pin } = invitation else {
        return Err(anyhow::anyhow!("invitation missing"));
    };
    match b
        .until("invitation discovery", move |vault| {
            match vault.connections() {
                Ok(c) => Ok(c.invitations.iter().any(|i| i.scope == scope)),
                Err(e) => Err(e),
            }
        })
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match b
        .control(Control::Accept {
            stream: scope.stream,
            issuer: a.fingerprint.clone(),
            pin,
            name: "Household".into(),
            kind: Kind::Shared,
        })
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match a.caught_up(archive, 2, 3).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match b.caught_up(archive, 2, 3).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    if guest.page(scope.stream, range).await.is_ok() {
        return Err(anyhow::anyhow!("history cutoff bypassed"));
    }
    let detail = match b.client.store.call(move |v| v.detail(key)).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if detail.item.title != "Water the seedlings" {
        return Err(anyhow::anyhow!("snapshot mismatch"));
    }
    let alert = match a
        .client
        .store
        .call(|vault| vault.claim(Timestamp::now()))
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(alert) = alert else {
        return Err(anyhow::anyhow!("no due alert"));
    };
    let submitted = match a
        .client
        .store
        .call(move |vault| vault.submitted(alert.handle, Some("synthetic"), Timestamp::now()))
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !submitted {
        return Err(anyhow::anyhow!("simulated alert was not accepted"));
    }
    match b.control(Control::Standby { paused: true }).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let restored = match crate::snapshot::fork(lab, git_backup).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let action = Uuid::now_v7();
    match b
        .client
        .request(Request::Act {
            id: action,
            occasion: Box::new(occurrence),
            outcome: Outcome::Done { amount: 1 },
            supersedes: None,
        })
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let offline = match b.client.store.call(|v| v.pending()).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if offline != Some(true) {
        return Err(anyhow::anyhow!("offline action was not marked urgent"));
    }
    let reconnect = std::time::Instant::now();
    match b.control(Control::Standby { paused: false }).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match a
        .until("remote notification cancellation", move |v| {
            match v.cancellations() {
                Ok(pending) => Ok(pending.iter().any(|item| item.handle == alert.handle)),
                Err(e) => Err(e),
            }
        })
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let cancel_us = reconnect.elapsed().as_micros();
    let history = match a.client.store.call(move |v| v.history(key, None)).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if history
        .iter()
        .filter(|(_, entry)| entry.id == action)
        .count()
        != 1
    {
        return Err(anyhow::anyhow!("action not applied exactly once"));
    }
    match a.caught_up(archive, 2, 4).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match b.caught_up(archive, 2, 4).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match a
        .until("peer receipt", move |v| match v.connections() {
            Ok(c) => Ok(c
                .archives
                .iter()
                .any(|d| d.scope.archive == archive && d.applied == 2 && d.devices == 2)),
            Err(e) => Err(e),
        })
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match crate::recovery::exercise(restored, scope.stream, &a, &b).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match crate::permissions::exercise(&a, &b, archive).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match crate::permissions::withdraw(&a, &b, &guest, scope.stream, key, range).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let pages = match lab.pages() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if pages.memory_hits < 2 {
        return Err(anyhow::anyhow!(
            "permission checks did not exercise warmed pages"
        ));
    }
    match crate::retirement::exercise(lab, &a, &b, archive).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match a.host.close().await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match b.host.close().await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let report = serde_json::json!({"group":group,"cached_pages":pages,"retired_devices":2,"reuse_closed_both_transports":true,"protocols":["sse","webtransport"],"verified_position":4,
        "simulated_cancel_us":cancel_us,"verified_restored_suffix":true,"withdrawn":true,"roles_checked":true,"classical_refused":true,"missing_account_proof_refused":true});
    println!("{report}");
    Ok(())
}
