//! Per-chore days are independent of aggregate completion percentages. A past
//! scheduled day without a check-in is a gap. Today stays actionable until midnight.
use crate::{
    analytics::Summary,
    client::{Day, Ref},
};
use jiff::civil::Date;
use serde::{Deserialize, Serialize};

/// A report can page over every schedule while retaining a fixed number of strips.
pub const LIMIT: usize = 128;

#[derive(Debug, Copy, Clone, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    #[default]
    Rest,
    Paused,
    Skipped,
    Planned,
    Open,
    Gap,
    Partial,
    Done,
}

impl Mark {
    /// Early check-ins are already real actions even though the adherence denominator
    /// excludes them until their planned time. Goal totals already include early actions.
    pub fn record(&mut self, counts: Summary, ended: bool, early: bool) {
        let checked = counts.done > 0 || early || matches!(self, Self::Done | Self::Partial);
        let open = counts.missed > 0 || matches!(self, Self::Open | Self::Gap);
        let planned = counts.upcoming > u64::from(early) || *self == Self::Planned;
        *self = if checked {
            if open || planned || *self == Self::Partial {
                Self::Partial
            } else {
                Self::Done
            }
        } else if open {
            if ended { Self::Gap } else { Self::Open }
        } else if planned {
            Self::Planned
        } else if counts.skipped > 0 || *self == Self::Skipped {
            Self::Skipped
        } else if counts.paused > 0 {
            Self::Paused
        } else {
            *self
        };
    }

    /// Text equivalents for compact visual indicators.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rest => "Not scheduled",
            Self::Paused => "Paused",
            Self::Skipped => "Skipped",
            Self::Planned => "Upcoming",
            Self::Open => "Still open",
            Self::Gap => "Gap",
            Self::Partial => "Partial",
            Self::Done => "Done",
        }
    }
}

/// Dates use the exact same indices as the chart and daily totals.
#[derive(Debug, Serialize, Deserialize)]
pub struct Chore {
    pub key: Ref,
    pub title: String,
    pub marks: Vec<Mark>,
    pub checked: u16,
    pub gaps: u16,
    /// Consecutive missed days form one break. Days with no obligation stay neutral.
    #[serde(default)]
    pub returns: u16,
    pub last_gap: Option<Date>,
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Chores {
    pub rows: Vec<Chore>,
    pub more: bool,
}

impl Chores {
    /// Do not infer gaps for an item whose expansion exhausted the page budget.
    pub fn push(&mut self, key: Ref, title: String, marks: Vec<Mark>, days: &[Day]) {
        if self.rows.len() >= LIMIT || marks.len() != days.len() || days.len() > 366 {
            self.more = true;
            return;
        }
        let mut row = Chore {
            key,
            title,
            marks,
            checked: 0,
            gaps: 0,
            returns: 0,
            last_gap: None,
        };
        let mut after_gap = false;
        for (mark, day) in row.marks.iter().zip(days) {
            match mark {
                Mark::Done | Mark::Partial => {
                    row.checked += 1;
                    row.returns += u16::from(after_gap);
                    after_gap = false;
                }
                Mark::Gap => {
                    after_gap = true;
                    row.gaps += 1;
                    row.last_gap = Some(day.date);
                }
                _ => {}
            }
        }
        self.rows.push(row);
    }

    /// A cursor splits items, never revisions of a single item.
    pub fn append(&mut self, other: Self) {
        let room = LIMIT.saturating_sub(self.rows.len());
        self.more |= other.more || other.rows.len() > room;
        self.rows.extend(other.rows.into_iter().take(room));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gap_requires_a_closed_day_without_any_check_in() {
        let mut mark = Mark::Rest;
        let overdue = Summary {
            missed: 1,
            ..Default::default()
        };
        mark.record(overdue, false, false);
        assert_eq!(mark, Mark::Open);
        mark.record(overdue, true, false);
        assert_eq!(mark, Mark::Gap);
        mark.record(
            Summary {
                done: 1,
                ..Default::default()
            },
            true,
            false,
        );
        assert_eq!(mark, Mark::Partial);
        mark.record(
            Summary {
                skipped: 1,
                ..Default::default()
            },
            true,
            false,
        );
        assert_eq!(mark, Mark::Partial);
    }

    #[test]
    fn early_check_ins_do_not_hide_remaining_slots() {
        let mut mark = Mark::Rest;
        let later = Summary {
            upcoming: 1,
            ..Default::default()
        };
        mark.record(later, false, true);
        assert_eq!(mark, Mark::Done);
        mark.record(later, false, false);
        assert_eq!(mark, Mark::Partial);
        let mut reverse = Mark::Rest;
        reverse.record(later, false, false);
        reverse.record(later, false, true);
        assert_eq!(mark, reverse);
    }

    #[test]
    fn days_without_opportunities_do_not_count_as_gaps() {
        let mut mark = Mark::Rest;
        mark.record(
            Summary {
                paused: 2,
                ..Default::default()
            },
            true,
            false,
        );
        assert_eq!(mark, Mark::Paused);
        mark.record(
            Summary {
                skipped: 1,
                ..Default::default()
            },
            true,
            false,
        );
        assert_eq!(mark, Mark::Skipped);
        mark.record(Summary::default(), true, false);
        assert_eq!(mark, Mark::Skipped);
    }

    #[test]
    fn a_page_cannot_silently_discard_a_strip_or_shift_its_dates() {
        let key = Ref {
            archive: uuid::Uuid::nil(),
            item: uuid::Uuid::nil(),
        };
        let days = [Day {
            date: jiff::civil::date(2028, 2, 29),
            counts: Summary::default(),
            work: 0,
        }];
        let mut ranges = Chores::default();
        for _ in 0..LIMIT - 1 {
            ranges.push(key, "One".into(), vec![Mark::Gap], &days);
        }
        let mut tail = Chores::default();
        for _ in 0..2 {
            tail.push(key, "Two".into(), vec![Mark::Partial], &days);
        }
        ranges.append(tail);
        assert!(ranges.more);
        assert_eq!(ranges.rows.len(), LIMIT);
        assert_eq!(ranges.rows[0].last_gap, Some(days[0].date));
        assert_eq!(ranges.rows[LIMIT - 1].checked, 1);
        let mut invalid = Chores::default();
        invalid.push(key, "Shifted".into(), Vec::new(), &days);
        assert!(invalid.more && invalid.rows.is_empty());
    }

    #[test]
    fn a_run_of_gaps_counts_one_return_across_rest_or_skip_days() {
        use Mark::*;
        let days: Vec<_> = (1..=10)
            .map(|n| Day {
                date: jiff::civil::date(2026, 10, n),
                counts: Summary::default(),
                work: 0,
            })
            .collect();
        let key = Ref {
            archive: uuid::Uuid::nil(),
            item: uuid::Uuid::nil(),
        };
        let marks = vec![
            Gap, Gap, Rest, Partial, Done, Skipped, Done, Gap, Paused, Done,
        ];
        let mut chores = Chores::default();
        chores.push(key, "Read a page".into(), marks, &days);
        let row = &chores.rows[0];
        assert_eq!((row.checked, row.gaps, row.returns), (4, 3, 2));
    }
}
