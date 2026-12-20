//! Per-device review of conflicting changes. Reopening a task always fetches the current version.
use crate::{
    error::{Fault, Result, id},
    gate::Mobile,
};
use sillok::local::api::{Reply, Request};

#[derive(uniffi::Record)]
pub struct CompetingEdit {
    pub sequence: i64,
    pub archive: String,
    pub operation: String,
    pub name: String,
    pub when_ms: i64,
    pub mine: bool,
    pub item: Option<String>,
    pub title: Option<String>,
    pub label: String,
    pub proposed: String,
}

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// Use the same archive scope as the native page badge.
    pub async fn conflicts(
        &self,
        archive: String,
        before: Option<i64>,
    ) -> Result<Vec<CompetingEdit>> {
        let archive = if archive.is_empty() {
            None
        } else {
            let key = match id(&archive) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            Some(key)
        };
        let reply = match self.request(Request::Conflicts { archive, before }).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Reply::Conflicts(rows) = reply else {
            return Err(Fault::Failed);
        };
        Ok(rows
            .into_iter()
            .map(|edit| CompetingEdit {
                sequence: edit.sequence,
                archive: edit.archive.to_string(),
                operation: edit.operation.to_string(),
                name: edit.name,
                when_ms: edit.at.as_millisecond(),
                mine: edit.mine,
                item: edit.item.map(|v| v.to_string()),
                title: edit.title,
                label: edit.label,
                proposed: edit.proposed,
            })
            .collect())
    }

    /// Close only the specified badge on this profile.
    pub async fn mark_reviewed(&self, archive: String, operation: String) -> Result<()> {
        let archive = match id(&archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let operation = match id(&operation) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.write(Request::Acknowledge { archive, operation })
            .await
    }
}
