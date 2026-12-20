//! Verify what a newly started native app can access, including stale UI and cancelled watches.
use super::{
    actions::EditBatch,
    browse::{Browse, PaneKind},
    error::{Fault, Result},
    gate::Mobile,
};
use std::time::Duration;

fn today() -> Browse {
    Browse {
        section: PaneKind::Today,
        date: "2026-12-21".into(),
        zone: "America/Denver".into(),
        search: String::new(),
        area: crate::search::SearchScope::Summary,
        archive: String::new(),
        category: String::new(),
        view: String::new(),
        view_archive: String::new(),
        parent: String::new(),
        only: String::new(),
        cursor: None,
    }
}

#[tokio::test]
async fn offline_change_cancel_and_restart() -> Result<()> {
    let dir = match tempfile::tempdir() {
        Ok(v) => v,
        Err(_) => return Err(Fault::Failed),
    };
    let name = dir.path().to_string_lossy();
    let phone = Mobile::new(name.to_string());
    let kit = match phone.new_kit() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let saved = match phone
        .unlock(
            "synthetic long native password".into(),
            Some(kit),
            None,
            true,
        )
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(key) = saved else {
        return Err(Fault::Failed);
    };
    let library = match phone.library().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let unchanged =
        tokio::time::timeout(Duration::from_millis(10), phone.changed(library.generation)).await;
    assert!(unchanged.is_err());
    let mut form = match phone
        .compose(
            library.personal,
            String::new(),
            "2026-12-21".into(),
            "America/Denver".into(),
            "08:00".into(),
        )
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    form.title = "Offline".into();
    match phone.save(form).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let generation = match phone.changed(library.generation).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(generation > library.generation);
    let mut agenda = match phone.agenda(today()).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(row) = agenda.rows.pop() else {
        return Err(Fault::Failed);
    };
    let identity = row.identity;
    let mut stale = match phone
        .compose(
            identity.archive.clone(),
            identity.item.clone(),
            "2026-12-21".into(),
            "UTC".into(),
            "14:00".into(),
        )
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match phone
        .patch(vec![identity], EditBatch::Activate, String::new())
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    stale.title = "Local title".into();
    let archive = stale.identity.archive.clone();
    let slot = stale.slot.clone();
    match phone.keep_draft(stale).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let stale = match phone.resume_draft(archive.clone(), slot.clone()).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(matches!(phone.save(stale).await, Err(Fault::Conflict)));
    drop(phone);
    // An OS kill releases the writer lock. In-process Drop is asynchronous.
    let replacement = Mobile::new(name.to_string());
    for _ in 0..25 {
        if replacement.restore(key.clone(), true).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let resumed = match replacement.agenda(today()).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(
        resumed.rows.first().map(|r| r.title.as_str()),
        Some("Offline")
    );
    let labels = match replacement.drafts().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(labels.len(), 1);
    assert_eq!(
        labels.first().map(|row| row.title.as_str()),
        Some("Local title")
    );
    let form = match replacement.resume_draft(archive, slot).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let review = match replacement.compare_edit(form).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(!review.overlap);
    assert_eq!(review.proposal.status, "Active");
    assert_eq!(review.proposal.title, "Local title");
    match replacement.save(review.proposal).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let labels = match replacement.drafts().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(labels.is_empty());
    let updated = match replacement.agenda(today()).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let waiting = replacement.changed(updated.generation);
    let (result, closed) = tokio::join!(waiting, replacement.seal());
    match closed {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    assert!(matches!(result, Err(Fault::Locked)));
    assert!(replacement.restore(key, true).await.is_err());
    Ok(())
}
