//! Resumable, encrypted drafts. Nothing on this shelf can change a remote
//! task, schedule a notification or publish an unreviewed change.
use crate::{
    composer::Composer,
    error::{Fault, Result, id},
    gate::Mobile,
};
use jiff::{Timestamp, civil::Time};
use sillok::local::api::{Reply, Request};
use sillok_core::client::{Detail, Ref};
use sillok_forms::edit::Editor;
use uuid::Uuid;

#[derive(uniffi::Record)]
pub struct SavedEdit {
    pub archive: String,
    pub slot: String,
    pub title: String,
    pub modified_ms: i64,
}

#[derive(uniffi::Record)]
pub struct EditReview {
    pub overlap: bool,
    pub changes: Vec<String>,
    pub proposal: Composer,
}

fn location(archive: &str, slot: &str) -> Result<Ref> {
    let archive = match id(archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let item = match id(slot) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if item.get_version_num() != 7 {
        return Err(Fault::Failed);
    }
    Ok(Ref { archive, item })
}

impl Composer {
    pub(crate) fn location(&self) -> Result<Ref> {
        location(&self.identity.archive, &self.slot)
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// Filter by live epoch and only materialize menu labels.
    pub async fn drafts(&self) -> Result<Vec<SavedEdit>> {
        let client = match self.client().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let rows = match client.store.call(|vault| vault.shelved()).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(rows
            .into_iter()
            .map(|value| SavedEdit {
                archive: value.slot.archive.to_string(),
                slot: value.slot.item.to_string(),
                title: value.title,
                modified_ms: value.modified_ms,
            })
            .collect())
    }

    pub async fn keep_draft(&self, draft: Composer) -> Result<()> {
        let slot = match draft.location() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let data = match serde_json::to_string(&draft) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if data.len() > 65536 {
            return Err("This draft exceeds 64 KiB. Shorten the notes or save the item.".into());
        }
        let client = match self.client().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match client
            .store
            .call(move |vault| vault.shelve(slot, &data, Timestamp::now()))
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    pub async fn discard_draft(&self, archive: String, slot: String) -> Result<()> {
        let key = match location(&archive, &slot) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let client = match self.client().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match client
            .store
            .call(move |vault| vault.shelve(key, "", Timestamp::now()))
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    pub async fn resume_draft(&self, archive: String, slot: String) -> Result<Composer> {
        let key = match location(&archive, &slot) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let state = match self.state().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !state.archives.iter().any(|a| {
            a.scope.archive == key.archive && a.role.allows(sillok_core::policy::Class::Edit)
        }) {
            return Err(Fault::Denied);
        }
        drop(state);
        let reply = match self.request(Request::Resume(key)).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Reply::Draft(Some(row)) = reply else {
            return Err(Fault::Failed);
        };
        let draft: Composer = match serde_json::from_str(&row.content) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let saved = match draft.location() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if key != saved {
            return Err(Fault::Failed);
        }
        Ok(draft)
    }

    /// Comparison never publishes changes. The proposal has the latest base.
    pub async fn compare_edit(&self, mut draft: Composer) -> Result<EditReview> {
        let Some(raw) = draft.observed.take() else {
            return Err(Fault::Conflict);
        };
        let original: Box<Detail> = match serde_json::from_str(&raw) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        drop(raw);
        let day = jiff::tz::TimeZone::UTC.to_datetime(Timestamp::now()).date();
        let editor = Editor::open(original, day, "UTC", Time::MIN);
        let slot = std::mem::take(&mut draft.slot);
        let mut form = match draft.apply(editor) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let reply = match self.request(Request::Detail(form.key)).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Reply::Detail(latest) = reply else {
            return Err(Fault::Failed);
        };
        let (overlap, changes) = match form.review(latest) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut proposal = match Composer::try_from(form) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        proposal.slot = slot;
        Ok(EditReview {
            overlap,
            changes,
            proposal,
        })
    }

    /// A private copy is a new local form, never an implicit publication.
    pub async fn private_copy(&self, mut draft: Composer) -> Result<Composer> {
        let state = match self.state().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        draft.identity.archive = state.personal.to_string();
        draft.identity.item = Uuid::now_v7().to_string();
        draft.identity.version.clear();
        draft.slot = Uuid::now_v7().to_string();
        draft.revision = None;
        draft.preference = None;
        draft.observed = None;
        draft.explanation.clear();
        draft.categories.clear();
        draft.parent.clear();
        draft.enabled = false;
        draft.strong = false;
        draft.follow = false;
        draft.fields.insert("assignee".into(), "anyone".into());
        Ok(draft)
    }
}
