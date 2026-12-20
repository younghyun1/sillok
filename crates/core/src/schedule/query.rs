//! Queries shared by the preview, helper and action validator.

use super::{
    clock,
    expand::{PAGE, Window},
    rule::{Cadence, Rule},
    slot::{Anchor, Nominal, Slot},
};
use crate::{Error, Result};
use jiff::{SignedDuration, Timestamp};

impl Rule {
    /// Stop elapsed rules once all moved candidates have passed.
    pub(super) fn has_later_move(&self, ordinal: u64) -> bool {
        self.exceptions.iter().any(|ex| {
            matches!(ex.original,Nominal::Ordinal(n) if n>=ordinal) && ex.moved_to.is_some()
        })
    }

    /// Return the first page in a bounded range. Callers that need completeness use expand.
    pub fn upcoming(
        &self,
        from: Timestamp,
        until: Timestamp,
        anchor: Option<Anchor>,
        limit: usize,
    ) -> Result<Vec<Slot>> {
        if !(1..=PAGE).contains(&limit) {
            return Err(Error::Limit);
        }
        let mut cursor = match self.expand(Window {
            from,
            until,
            anchor,
        }) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut out = Vec::with_capacity(limit.min(16));
        // A pathological sparse rule must never monopolize the helper.
        for _ in 0..32 {
            let part = match cursor.page(limit - out.len()) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            out.extend(part);
            if out.len() == limit || cursor.finished() {
                out.sort_unstable_by_key(|s| (s.when, s.nominal));
                return Ok(out);
            }
        }
        Err(Error::Limit)
    }

    /// Recalculate a submitted slot rather than trusting any timestamp or offset supplied by an action.
    pub fn verify(&self, slot: &Slot, anchor: Option<Anchor>) -> Result<()> {
        let until = match slot.when.checked_add(SignedDuration::from_millis(1)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let choices = match self.upcoming(slot.when, until, anchor, PAGE) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if choices.contains(slot) {
            Ok(())
        } else {
            Err(Error::Reference)
        }
    }

    /// A goal without reminder times remains in Today but emits no OS request.
    pub fn has_alert_times(&self) -> bool {
        !matches!(&self.cadence,Cadence::Goal{reminders,..} if reminders.is_empty())
    }

    /// Require at least one reachable occurrence before saving any revision.
    pub fn first(&self) -> Result<Slot> {
        let zone = match self.validate() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let (first, _) = match clock::resolve(&zone, self.start) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let slots = match self.upcoming(first, Timestamp::MAX, None, 1) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match slots.into_iter().next() {
            Some(slot) => Ok(slot),
            None => Err(Error::Invalid("unreachable schedule")),
        }
    }
}
