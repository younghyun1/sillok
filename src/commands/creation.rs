//! Preserve the existing Work event vocabulary, including on replicas with older readers.
use super::{ctx::Ctx, record::written};
use crate::{
    cli::output::outcome::Outcome,
    domain::{event::kind::EventKind, record::Record, text},
    error::SillokError as Error,
};

/// One creation, optionally followed by an amendment, per logical input.
#[derive(Default)]
pub(super) struct Entries {
    kinds: Vec<EventKind>,
    pub count: usize,
}

impl Entries {
    /// Keep all validation ahead of opening the store for a batch.
    pub fn add(&mut self, kind: EventKind, body: Option<String>) -> Result<(), Error> {
        let note = match text::optional_detail(body, "body") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let record_id = match kind.record_id() {
            Some(id) if kind.created_kind().is_some() => id,
            _ => {
                return Err(Error::operation(
                    "invalid_event",
                    "expected a creation event",
                ));
            }
        };
        self.kinds.push(kind);
        if note.is_some() {
            self.kinds.push(EventKind::RecordAmended {
                record_id,
                note,
                text: None,
                status: None,
                purpose: None,
                clear_purpose: false,
                tags: None,
                clear_note: false,
            });
        }
        self.count += 1;
        Ok(())
    }

    /// Append atomically and return only each entry's final state, in input order.
    pub fn write(self, ctx: &mut Ctx) -> Result<Vec<Record>, Error> {
        let stamp = ctx.stamp();
        let mut store = match ctx.open_or_create() {
            Ok(store) => store,
            Err(error) => return Err(error),
        };
        let mut records = match store.append_all(stamp, self.kinds) {
            Ok(records) => records,
            Err(error) => return Err(error),
        };
        drop(store);
        if records.len() != self.count {
            // dedup_by passes the later element first and removes it on a match.
            records.dedup_by(|later, earlier| {
                if later.id != earlier.id {
                    return false;
                }
                std::mem::swap(later, earlier);
                true
            });
        }
        Ok(records)
    }
}

/// Create a single task or objective with the same semantics as JSON Lines input.
pub(super) fn one(
    ctx: &mut Ctx,
    command: &'static str,
    kind: EventKind,
    body: Option<String>,
) -> Result<Outcome, Error> {
    let mut entries = Entries::default();
    match entries.add(kind, body) {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    if ctx.queue {
        return entries.queue(ctx, command, false);
    }
    let records = match entries.write(ctx) {
        Ok(records) => records,
        Err(error) => return Err(error),
    };
    match records.as_slice() {
        [record] => Ok(written(ctx, command, record)),
        _ => Err(Error::operation(
            "invalid_event",
            "expected one created record",
        )),
    }
}

impl Entries {
    /// IDs are allocated during ordinary validation, before the queued acknowledgement.
    pub(super) fn queue(
        self,
        ctx: &mut Ctx,
        command: &'static str,
        batch: bool,
    ) -> Result<Outcome, Error> {
        use crate::vault::{inbox, submissions::Submission};
        let ids: Vec<_> = self
            .kinds
            .iter()
            .filter(|event| event.created_kind().is_some())
            .filter_map(EventKind::record_id)
            .map(|id| id.to_string())
            .collect();
        let data = match ids.as_slice() {
            [id] if !batch => serde_json::json!({"queued":true,"id":id}),
            _ => serde_json::json!({"queued":true,"ids":ids}),
        };
        let stamp = ctx.stamp();
        if let Err(error) = inbox::enqueue(&ctx.store_path, Submission::Work(stamp, self.kinds)) {
            return Err(error);
        }
        ctx.warnings
            .push("Queued locally until unlock. Archive validation is pending.".into());
        Ok(Outcome::write(command, ids, data).with_warnings(std::mem::take(&mut ctx.warnings)))
    }
}
