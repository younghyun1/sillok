//! Typed navigation into a single editor. A stale view cannot silently overwrite newer remote edits.
use crate::{
    composer::Composer,
    error::{Fault, Result, id, optional},
    gate::Mobile,
};
use jiff::{
    Timestamp,
    civil::{Date, Time},
};
use sillok::local::api::{Reply, Request};
use sillok_core::client::Ref;
use sillok_forms::{
    edit::{Creation, Editor},
    parse::parse,
};
use uuid::Uuid;

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// Blank item ID means local capture. The phone supplies a suggested time, never the acting clock.
    pub async fn compose(
        &self,
        archive: String,
        item: String,
        date: String,
        zone: String,
        time: String,
    ) -> Result<Composer> {
        let archive = match id(&archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let item = match optional(&item) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let date = match parse(&date, "Choose a date.") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let time = match parse(&time, "Choose a time.") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let form = match self.editor(archive, item, date, &zone, time).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Composer::try_from(form)
    }

    /// Preview and save use the same original rule, timezone and membership validation.
    pub async fn preview(&self, draft: Composer) -> Result<Vec<String>> {
        let (form, device, shared) = match self.resolve(draft).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let values = match form.week(Timestamp::now(), device, shared) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(values)
    }

    pub async fn save(&self, draft: Composer) -> Result<()> {
        let slot = match draft.location() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let (mut form, device, shared) = match self.resolve(draft).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mutations = match form.commands(Timestamp::now(), device, shared) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let client = match self.client().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match client.commit_edit(slot, mutations).await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }
}

impl Mobile {
    async fn editor(
        &self,
        archive: Uuid,
        item: Option<Uuid>,
        date: Date,
        zone: &str,
        time: Time,
    ) -> Result<Editor> {
        let Some(item) = item else {
            return Ok(Editor::new(archive, Creation::Task, date, zone, time));
        };
        let reply = match self.request(Request::Detail(Ref { archive, item })).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Reply::Detail(detail) = reply else {
            return Err(Fault::Failed);
        };
        Ok(Editor::open(detail, date, zone, time))
    }

    /// Reload the verified base, then merge inputs. A subsequent writer race is fenced at commit.
    async fn resolve(&self, draft: Composer) -> Result<(Editor, Uuid, bool)> {
        let key = match draft.identity.key() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let prior = (!draft.identity.version.is_empty()).then_some(key.item);
        let state = match self.state().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Some(book) = state
            .archives
            .iter()
            .find(|v| v.scope.archive == key.archive)
        else {
            return Err(Fault::Denied);
        };
        let shared = book.kind == "shared";
        let device = state.device;
        drop(state);
        // A new form supplies every field. Defaults are used only for a task with no prior schedule.
        let today = jiff::tz::TimeZone::UTC.to_datetime(Timestamp::now()).date();
        let base = match self
            .editor(key.archive, prior, today, "UTC", Time::MIN)
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let form = match draft.apply(base) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok((form, device, shared))
    }
}
