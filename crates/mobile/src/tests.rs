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

#[test]
fn inspecting_a_day_preserves_the_archive_and_item() -> Result<()> {
    let mut query = today();
    let archive = uuid::Uuid::now_v7();
    let item = uuid::Uuid::now_v7();
    query.archive = archive.to_string();
    query.only = item.to_string();
    let request = match query.query() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(
        request.only,
        Some(sillok_core::client::Ref { archive, item })
    );
    Ok(())
}

#[tokio::test]
async fn offline_change_cancel_and_restart() -> Result<()> {
    let dir = match tempfile::tempdir() {
        Ok(v) => v,
        Err(_) => return Err(Fault::Failed),
    };
    let name = dir.path().to_string_lossy();
    let phone = Mobile::new(name.to_string());
    assert!(matches!(phone.diagnostics(false).await, Err(Fault::Locked)));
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
    let initial = phone.session_remaining_ms().await;
    assert!((1..=86_400_000).contains(&initial));
    let library = match phone.library().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let diagnostics = match phone.diagnostics(false).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(
        diagnostics
            .first()
            .is_some_and(|text| text.contains("Since startup"))
    );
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
    let remaining = replacement.session_remaining_ms().await;
    assert!((1..initial).contains(&remaining));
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
    assert_eq!(replacement.session_remaining_ms().await, 0);
    assert!(matches!(
        replacement.restore(key, true).await,
        Err(Fault::Locked)
    ));
    Ok(())
}
#[tokio::test]
async fn interrupted_creation_uses_confirmed_kit_and_original_password() -> Result<()> {
    use sillok::vault::migration::{Progress, enroll_watching};
    use sillok_wire::{box_key::Cost, local::Kit};

    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(_) => return Err(Fault::Failed),
    };
    let phone = Mobile::new(dir.path().to_string_lossy().into_owned());
    let password = "synthetic interrupted vault setup";
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut verified = false;
    let result = enroll_watching(
        &phone.path,
        password,
        &kit,
        false,
        Cost::PORTABLE,
        &mut |step| {
            if step == Progress::Verified {
                verified = true;
                return Err(std::io::Error::from(std::io::ErrorKind::Interrupted).into());
            }
            Ok(())
        },
    );
    assert!(verified && result.is_err());
    let pending = match phone.enrolled().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(pending);
    assert!(matches!(
        phone
            .unlock("wrong synthetic password".into(), None, None, false)
            .await,
        Err(Fault::Access)
    ));
    assert!(!phone.path.exists());
    match phone.unlock(password.into(), None, None, false).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let state = match phone.library().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(!state.personal.is_empty());
    match phone.seal().await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let fresh = match phone.new_kit() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match phone
        .unlock(
            "new synthetic password".into(),
            Some(fresh),
            Some(kit.reveal().to_string()),
            false,
        )
        .await
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let restored = match phone.library().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(state.personal, restored.personal);
    phone.seal().await
}
