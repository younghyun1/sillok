//! One civil calendar for navigation and editable date fields.
use super::{
    events::{Message, Panel, Ui},
    model::App,
};
use iced::Task;
use jiff::{Span, civil::Date};
use sillok_forms::{edit::Field, schedule::RuleField};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Agenda,
    Due,
    Bulk,
    Rule(RuleField),
}

impl Target {
    /// Keep hand-entered ISO dates and calendar choices on the same validation path.
    pub fn input(self, value: String) -> Ui {
        match self {
            Self::Rule(key) => Ui::Rule(key, value),
            Self::Bulk => Ui::Field(Field::BulkDate, value),
            Self::Due => Ui::Field(Field::Date, value),
            Self::Agenda => Ui::Back,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Agenda => "Go to date",
            Self::Due | Self::Bulk => "Due date",
            Self::Rule(RuleField::Start) => "Start date",
            Self::Rule(RuleField::Through) => "Final day",
            Self::Rule(RuleField::PauseFrom) => "Pause from",
            Self::Rule(_) => "Pause through",
        }
    }
}

#[derive(Clone, Copy)]
pub enum Pick {
    Show(Target),
    Shift(i8),
    Day(Date),
    Clear,
    Move(i8),
}

#[derive(Clone, Copy)]
pub struct Calendar {
    pub target: Target,
    pub selected: Option<Date>,
    pub focus: Date,
}

/// Position a civil day without relying on local midnight existing on that day.
pub fn leading(date: Date, sunday: bool) -> i64 {
    (i64::from(date.weekday().to_monday_zero_offset()) + i64::from(sunday)) % 7
}

pub fn step(day: Date, delta: i64) -> Option<Date> {
    let span = match Span::new().try_days(delta) {
        Ok(value) => value,
        Err(_) => return None,
    };
    match day.checked_add(span) {
        Ok(value) => Some(value),
        Err(_) => None,
    }
}

fn parse(value: &str) -> Option<Date> {
    match value.parse() {
        Ok(day) => Some(day),
        Err(_) => None,
    }
}

fn month(day: Date, change: i8) -> Option<Date> {
    match day.checked_add(Span::new().months(change)) {
        Ok(value) => Some(value),
        Err(_) => None,
    }
}

impl App {
    pub fn date_input(&mut self, intent: Ui) -> Task<Message> {
        if let Ui::Calendar(Pick::Show(target)) = intent {
            let selected = match (target, self.panel) {
                (Target::Agenda, Panel::Main) => Some(self.query.date),
                (Target::Bulk, Panel::Bulk) => parse(&self.bulk_date),
                (Target::Due, Panel::Editor) => self.editor.as_deref().and_then(|f| parse(&f.date)),
                (Target::Rule(key), Panel::Editor) => self
                    .editor
                    .as_deref()
                    .and_then(|f| parse(f.schedule.get(key))),
                _ => return Task::none(),
            };
            let focus = match selected {
                Some(d) => d,
                None => self.query.date,
            };
            self.calendar = Some(Calendar {
                target,
                selected,
                focus,
            });
            return Task::none();
        }
        let Some(mut picker) = self.calendar else {
            return Task::none();
        };
        let date = match intent {
            Ui::Back => {
                self.calendar = None;
                return Task::none();
            }
            Ui::Calendar(Pick::Day(day)) => Some(day),
            Ui::OpenFocused => Some(picker.focus),
            Ui::Calendar(Pick::Clear)
                if !matches!(
                    picker.target,
                    Target::Agenda | Target::Rule(RuleField::Start)
                ) =>
            {
                None
            }
            other => {
                let day = match other {
                    Ui::Previous => month(picker.focus, -1),
                    Ui::Next => month(picker.focus, 1),
                    Ui::Calendar(Pick::Shift(months)) => month(picker.focus, months),
                    Ui::Focus(vertical) => step(picker.focus, i64::from(vertical) * 7),
                    Ui::Calendar(Pick::Move(days)) => step(picker.focus, i64::from(days)),
                    _ => return Task::none(),
                };
                if let Some(day) = day {
                    picker.focus = day;
                    self.calendar = Some(picker);
                }
                return Task::none();
            }
        };
        self.calendar = None;
        if let Some(date) = date
            && picker.target == Target::Agenda
        {
            if self.query.pane == sillok_core::client::Pane::Insights {
                self.query.date = date;
                return self.navigate(Ui::InsightDays(self.days));
            }
            return self.navigate(Ui::Date(date));
        }
        let raw = match date {
            Some(day) => day.to_string(),
            None => String::new(),
        };
        match picker.target {
            Target::Bulk if self.panel == Panel::Bulk => {
                self.bulk_date = raw;
                Task::none()
            }
            Target::Due | Target::Rule(_) if self.panel == Panel::Editor => {
                self.edit(picker.target.input(raw))
            }
            _ => Task::none(),
        }
    }
}
