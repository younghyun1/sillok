//! Shared virtual row arithmetic for keyboard, scroll restoration and
//! the visible widget slice. A header never becomes a selectable task.
use jiff::Timestamp;
use sillok_core::client::{Card, Page, Tick};
pub const HEADER: f32 = 26.;
pub const PAGER: f32 = 38.;

/// A branch's page controls are part of its parent for scrolling and arrow-key movement.
fn extra(card: &Card) -> f32 {
    let header = if card.section.is_some() { HEADER } else { 0. };
    if card
        .node
        .and_then(|node| node.page)
        .is_some_and(|p| p.pages > 1)
    {
        header + PAGER
    } else {
        header
    }
}

fn uniform(page: &Page) -> bool {
    page.items
        .first()
        .is_none_or(|row| row.section.is_none() && row.node.is_none())
}

/// Sum headers through a bounded prefix. Without saved sections the
/// fast path uses the number of rows alone.
pub fn top(page: &Page, height: f32, index: usize) -> f32 {
    let n = index.min(page.items.len());
    let y = n as f32 * height;
    if uniform(page) {
        return y;
    }
    y + page.items.iter().take(n).map(extra).sum::<f32>()
}

/// Return the visible record including its optional header.
pub fn at(page: &Page, height: f32, y: f32) -> usize {
    if uniform(page) {
        return ((y / height) as usize).min(page.items.len());
    }
    let mut end = 0.;
    for (n, card) in page.items.iter().enumerate() {
        end += height + extra(card);
        if y < end {
            return n;
        }
    }
    page.items.len()
}

/// Borrow both halves so a burst of edits can collapse without obscuring pending reminders.
pub struct Rail<'a> {
    past: &'a [Tick],
    future: &'a [Tick],
    pub foldable: usize,
    pub boundary: usize,
}

impl<'a> Rail<'a> {
    /// The timeline is sorted. Count only non-actionable events at or before the marker.
    pub fn new(ticks: &'a [Tick], now: Timestamp, fold: bool, expanded: bool) -> Self {
        let (past, future) = ticks.split_at(ticks.partition_point(|tick| tick.when <= now));
        let mut foldable = 0;
        if fold {
            let count = past.iter().filter(|tick| !pending(tick)).count();
            if count >= 3 && count < ticks.len() {
                foldable = count;
            }
        }
        let boundary = if expanded {
            past.len()
        } else {
            past.len() - foldable
        };
        Self {
            past,
            future,
            foldable,
            boundary,
        }
    }

    /// Paging, the Now marker and rendering use the same filtered indices.
    pub fn len(&self) -> usize {
        self.boundary + self.future.len()
    }

    /// No second vector or owned labels while animating a row.
    pub fn visible(&self) -> impl Iterator<Item = &'a Tick> {
        let all = self.boundary == self.past.len();
        self.past
            .iter()
            .filter(move |tick| all || pending(tick))
            .chain(self.future)
    }
}

/// A snooze keeps the original time on the timeline and must remain reachable.
fn pending(tick: &Tick) -> bool {
    tick.planned.as_ref().is_some_and(|slot| slot.open())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillok_core::{
        client::{Occasion, Ref},
        schedule::slot::{Nominal, Slot, SlotKey},
    };
    use uuid::Uuid;

    /// Interleave an open opportunity with enough older events to cross a paging boundary.
    #[test]
    fn earlier_activity_keeps_pending_and_future_times_in_order() {
        let now = Timestamp::UNIX_EPOCH;
        let future = now + jiff::SignedDuration::from_hours(1);
        let key = Ref {
            archive: Uuid::nil(),
            item: Uuid::from_u128(1),
        };
        let wall = jiff::civil::date(1970, 1, 1).at(0, 0, 0, 0);
        let nominal = Nominal::Wall(wall);
        let occasion = Occasion {
            key: SlotKey {
                archive: key.archive,
                series: key.item,
                revision: key.item,
                nominal,
                member: None,
            },
            slot: Slot {
                nominal,
                wall,
                when: now,
                offset_seconds: 0,
                adjusted: false,
                moved: false,
                paused: false,
                skipped: false,
            },
            amount: 1,
            eligible: true,
            action: None,
            actor: None,
            actual: None,
            outcome: None,
        };
        let ticks: Vec<Tick> = (0..36)
            .map(|i| Tick {
                activity: None,
                key,
                can_undo: false,
                finished: None,
                label: String::new(),
                planned: matches!(i, 1 | 32 | 35).then_some(occasion),
                when: if i == 35 { future } else { now },
            })
            .collect();
        let folded = Rail::new(&ticks, now, true, false);
        assert_eq!((folded.foldable, folded.boundary, folded.len()), (33, 2, 3));
        for (entry, index) in folded.visible().zip([1, 32, 35]) {
            assert!(std::ptr::eq(entry, &ticks[index]));
        }
        let full = Rail::new(&ticks, now, true, true);
        assert_eq!((full.visible().count(), full.boundary), (36, 35));
        assert_eq!(Rail::new(&ticks, now, false, false).foldable, 0);
        assert_eq!(Rail::new(&ticks[2..32], now, true, false).foldable, 0);
    }
}
