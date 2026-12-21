//! Edit individual times while preserving the existing comma-separated draft format.

use super::{events::Message, model::App};
use iced::{Task, widget::operation};
use sillok_forms::schedule::RuleField;

/// Limit the number of separate inputs. Longer pasted schedules keep the bulk editor.
pub const FIELDS: [(&str, &str); 8] = [
    ("times", "Time 1"),
    ("time-2", "Time 2"),
    ("time-3", "Time 3"),
    ("time-4", "Time 4"),
    ("time-5", "Time 5"),
    ("time-6", "Time 6"),
    ("time-7", "Time 7"),
    ("time-8", "Time 8"),
];

#[derive(Clone)]
pub enum Edit {
    Add,
    Remove(usize),
    Input(usize, String),
}

impl Edit {
    /// Preserve invalid and unfinished fields for validation. Never schedule a guessed time.
    fn apply(self, raw: &mut String) -> Option<usize> {
        let count = raw.split(',').take(FIELDS.len() + 1).count();
        if count > FIELDS.len() {
            return None;
        }
        let index = match self {
            Self::Add => {
                if let Some(empty) = raw.split(',').position(|v| v.trim().is_empty()) {
                    return Some(empty);
                }
                if count == FIELDS.len() {
                    return None;
                }
                raw.push(',');
                return Some(count);
            }
            Self::Remove(i) | Self::Input(i, _) if i < count => i,
            _ => return None,
        };
        // Derive UTF-8 boundaries from the separator itself, including on partial pasted input.
        let start = raw
            .split(',')
            .take(index)
            .map(|v| v.len() + 1)
            .sum::<usize>();
        let length = match raw[start..].find(',') {
            Some(len) => len,
            None => raw.len() - start,
        };
        let end = start + length;
        match self {
            Self::Remove(_) => {
                if index + 1 < count {
                    raw.replace_range(start..=end, "");
                } else {
                    raw.truncate(start.saturating_sub(1));
                }
                Some(index.min(count.saturating_sub(2)))
            }
            Self::Input(_, value) => {
                let advance = value.ends_with(',');
                raw.replace_range(start..end, &value);
                if raw.split(',').take(FIELDS.len() + 1).count() > FIELDS.len() {
                    return Some(0);
                }
                advance.then_some(index + 1)
            }
            Self::Add => None,
        }
    }
}

impl App {
    /// Preview and persist the draft through the same path as a direct rule edit.
    pub(super) fn edit_time(&mut self, edit: Edit) -> Task<Message> {
        let Some(form) = &mut self.editor else {
            return Task::none();
        };
        let field = form.schedule.fields.entry(RuleField::Times).or_default();
        let focus = edit.apply(field);
        form.schedule.changed = true;
        form.dirty = true;
        self.preview();
        let save = self.changed();
        match focus.and_then(|index| FIELDS.get(index)) {
            Some((id, _)) => Task::batch([operation::focus(*id), save]),
            None => save,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Edit;

    #[test]
    fn adding_requires_an_explicit_time_and_keeps_neighbors() {
        let mut raw = String::from("08:00");
        assert_eq!(Edit::Add.apply(&mut raw), Some(1));
        assert_eq!(Edit::Add.apply(&mut raw), Some(1));
        assert_eq!(raw, "08:00,");
        assert_eq!(Edit::Input(1, "12:30, 17:30".into()).apply(&mut raw), None);
        assert_eq!(Edit::Remove(1).apply(&mut raw), Some(1));
        assert_eq!(raw, "08:00, 17:30");
        assert_eq!(Edit::Remove(0).apply(&mut raw), Some(0));
        assert_eq!(raw.trim(), "17:30");
        assert_eq!(Edit::Add.apply(&mut raw), Some(1));
        assert_eq!(Edit::Remove(1).apply(&mut raw), Some(0));
        assert_eq!(raw.trim(), "17:30");
    }

    #[test]
    fn input_is_bounded_and_keeps_pasted_text() {
        let mut raw = String::from("朝, noon");
        assert_eq!(Edit::Input(1, "09:00".into()).apply(&mut raw), None);
        assert_eq!(raw, "朝,09:00");
        assert_eq!(Edit::Remove(usize::MAX).apply(&mut raw), None);
        assert_eq!(raw, "朝,09:00");
        let pasted = "02:00,04:00,06:00,08:00,10:00,12:00,14:00,16:00";
        assert_eq!(Edit::Input(0, pasted.into()).apply(&mut raw), Some(0));
        assert_eq!(Edit::Add.apply(&mut raw), None);
        assert_eq!(raw, format!("{pasted},09:00"));
    }
}
