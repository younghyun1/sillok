//! Calendar-day summaries use the same zone, exception and clock rules as delivery.
use crate::edit::{Creation, Editor};
use jiff::{SignedDuration, Timestamp};
use sillok_core::schedule::clock::resolve;
use uuid::Uuid;

impl Editor {
    /// Seven civil days beginning today or at the future start. Cap dense previews explicitly.
    pub fn week(
        &self,
        now: Timestamp,
        device: Uuid,
        shared: bool,
    ) -> Result<Vec<String>, &'static str> {
        if self.creation != Creation::Chore {
            return Ok(Vec::new());
        }
        let previous = self.prior.as_ref().and_then(|v| v.plan.as_ref());
        let plan = match self.schedule.plan(previous, now, device, shared) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let rule = plan.rule;
        let zone = match rule.validate() {
            Ok(value) => value,
            Err(_) => return Err("Check the time zone and recurrence."),
        };
        let first = rule.start.date().max(zone.to_datetime(now).date());
        let last = match first.checked_add(SignedDuration::from_hours(24 * 7)) {
            Ok(value) => value,
            Err(_) => return Err("Choose an earlier start date."),
        };
        let until = match resolve(&zone, last.at(0, 0, 0, 0)) {
            Ok((value, _)) => value,
            Err(_) => return Err("Check the time zone."),
        };
        let slots = match rule.upcoming(now, until, None, 512) {
            Ok(value) => value,
            Err(_) => return Err("Check the schedule."),
        };
        let mut out = Vec::with_capacity(8);
        let mut pos = 0;
        while let Some(slot) = slots.get(pos) {
            let date = slot.wall.date();
            let mut end = pos;
            let mut count = 0;
            let mut sample = String::new();
            for next in &slots[pos..] {
                if next.wall.date() != date {
                    break;
                }
                if count < 3 {
                    if count > 0 {
                        sample.push_str(", ");
                    }
                    sample.push_str(&next.wall.strftime("%H:%M").to_string());
                    if next.paused {
                        sample.push_str(" paused");
                    } else if next.skipped {
                        sample.push_str(" skipped");
                    } else if next.adjusted {
                        sample.push_str(" adjusted");
                    }
                }
                count += 1;
                end += 1;
            }
            if count > 3 {
                sample.push_str(&format!(" +{}", count - 3));
            }
            out.push(format!("{} · {sample}", date.strftime("%a %d %b")));
            pos = end;
        }
        if slots.len() == 512 {
            out.push("Showing the first 512 times.".into());
        }
        if out.is_empty() {
            out.push("No times in the next seven days.".into());
        }
        Ok(out)
    }
}
