//! Presets expose the actual rule fields, resolved times, delivery policy and exceptions.

use crate::{
    app::{events::Ui, model::App},
    controls::{parts::*, styles::Kind},
    icon,
};
use iced::{
    Center,
    widget::{Row, column, container, row, rule},
};
use sillok_forms::{
    edit::{Editor, Field},
    schedule::{Preset, RuleField as F, Schedule},
};

/// One independently validated part of a partially typed rule.
fn value<'a>(schedule: &'a Schedule, key: F, label: &'static str, hint: &'static str) -> View<'a> {
    field(label, hint, schedule.get(key), move |raw| {
        Ui::Rule(key, raw)
    })
}

/// Parameters differ for elapsed time, wall time, calendar patterns and period goals.
pub fn view<'a>(app: &'a App, editor: &'a Editor) -> View<'a> {
    let s = &editor.schedule;
    let p = s.preset;
    let mut form = column![
        rule::horizontal(1),
        heading("Schedule", 16),
        super::cadence::chooser(app, editor)
    ]
    .spacing(12);
    let goal = matches!(p, Preset::DailyGoal | Preset::WeeklyGoal);
    if goal {
        form = form
            .push(value(s, F::Target, "Goal per period", "3"))
            .push(small(
                "Reminder times are optional and do not increase the goal.",
            ));
    } else if p == Preset::After {
        form = form.push(value(s, F::Step, "Minutes after completion", "60"));
    } else if p != Preset::Once {
        let (name, one, many) = match p {
            Preset::Interval | Preset::Local => ("Repeat interval in minutes", "minute", "minutes"),
            Preset::Weekly => ("Repeat interval in weeks", "week", "weeks"),
            Preset::Monthly | Preset::LastWeekday => {
                ("Repeat interval in months", "month", "months")
            }
            Preset::Yearly => ("Repeat interval in years", "year", "years"),
            _ => ("Repeat interval in days", "day", "days"),
        };
        let step = s.get(F::Step);
        let interval = named(name, "1", step, |raw| Ui::Rule(F::Step, raw));
        form = form.push(
            row![
                small("Repeat every"),
                container(interval).width(74),
                small(if step == "1" { one } else { many })
            ]
            .spacing(8)
            .align_y(Center),
        );
    }
    if p == Preset::Local {
        form = form.push(value(s, F::WindowEnd, "Stop before", "17:00"));
    }
    if p == Preset::Interval {
        form = form.push(
            row![
                value(s, F::WindowStart, "Window starts", "Optional"),
                value(s, F::WindowEnd, "Ends", "17:00")
            ]
            .spacing(8),
        );
    }
    if matches!(p, Preset::Weekly | Preset::Local) {
        form = form.push(super::cadence::weekdays(app, s));
    }
    if matches!(p, Preset::Yearly | Preset::Monthly) {
        if p == Preset::Yearly {
            form = form.push(value(s, F::Month, "Month", "1–12"));
        }
        form = form
            .push(value(s, F::MonthDay, "Day of month", "1–31"))
            .push(switch(
                "Use last day in shorter months",
                s.last,
                Ui::Rule(F::Missing, String::new()),
            ));
    }
    if s.advanced || editor.base.is_some() {
        form = form.push(value(s, F::Zone, "Time zone", "Area/City"));
    } else {
        form = form.push(small(format!("Times in {}", s.get(F::Zone))));
    }
    if app
        .archive(editor.key.archive)
        .is_some_and(|a| a.kind == "shared")
    {
        form = form.push(value(
            s,
            F::Assignee,
            "Who checks in",
            "anyone, each or member ID",
        ));
    } else if matches!(p, Preset::After | Preset::Interval) {
        form = form.push(small(
            "Elapsed intervals keep the same duration when you travel.",
        ));
    } else if s.advanced || editor.base.is_some() || s.follow {
        form = form.push(switch(
            "Follow this device after confirmation",
            s.follow,
            Ui::Follow,
        ));
    }
    form = form.push(forecast(&editor.preview));
    form = form.push(alarms(app, editor)).push(action(
        icon::sliders_horizontal(),
        if s.advanced {
            "Fewer options"
        } else {
            "Time zone, limits, pauses and units"
        },
        Ui::Advanced,
        Kind::Muted,
    ));
    if s.advanced {
        form = form.push(advanced(editor));
    }
    form.into()
}

/// Native notification settings are distinct from the current device mute switch.
fn alarms<'a>(app: &'a App, editor: &'a Editor) -> View<'a> {
    let s = &editor.schedule;
    let mut settings =
        column![switch("Reminders on all devices", s.enabled, Ui::Reminder)].spacing(6);
    if s.enabled {
        settings = settings
            .push(super::preferences::startup(app))
            .push(switch("Stronger alert", s.strong, Ui::Strong))
            .push(switch("Always hide details", s.sensitive, Ui::Sensitive))
            .push(switch("Quiet hours", s.quiet, Ui::Quiet));
        if s.quiet {
            settings = settings
                .push(
                    row![
                        value(s, F::QuietFrom, "From", "22:00"),
                        value(s, F::QuietUntil, "Until", "07:00")
                    ]
                    .spacing(8),
                )
                .push(switch(
                    "Defer instead of dropping",
                    s.defer,
                    Ui::Rule(F::Defer, String::new()),
                ));
        }
        settings=settings.push(small("The operating system controls sound, focus modes and delivery. Do not rely on this as your only critical alarm."));
        if let Some(old) = &editor.prior {
            settings = settings.push(switch("Mute here only", old.muted, Ui::Mute));
        }
    }
    settings.into()
}

/// Advanced fields preserve unmatched historical exceptions across unrelated edits.
fn advanced(editor: &Editor) -> View<'_> {
    let s = &editor.schedule;
    let mut form = column![
        super::dates::field_for(
            crate::app::dates::Target::Rule(F::Through),
            s.get(F::Through)
        ),
        value(s, F::Count, "Occurrence limit", "Optional"),
        super::dates::field_for(
            crate::app::dates::Target::Rule(F::PauseFrom),
            s.get(F::PauseFrom)
        ),
        super::dates::field_for(
            crate::app::dates::Target::Rule(F::PauseUntil),
            s.get(F::PauseUntil)
        )
    ]
    .spacing(10);
    if matches!(s.preset, Preset::Weekly | Preset::WeeklyGoal) {
        form = form.push(value(
            s,
            F::WeekStart,
            "Week starts on",
            "1 = Monday, 7 = Sunday",
        ));
    }
    if let Some(plan) = editor.prior.as_ref().and_then(|v| v.plan.as_ref()) {
        if !plan.rule.pauses.is_empty() && !s.clear_pauses {
            for pause in &plan.rule.pauses {
                form = form.push(small(format!("Paused {} to {}", pause.from, pause.through)));
            }
            form = form.push(labelled(
                "Clear saved pauses",
                Ui::ClearPauses,
                Kind::Outline,
            ));
        }
        form = form
            .push(field(
                "Move next time in this zone",
                "YYYY-MM-DD HH:MM",
                &editor.move_time,
                |v| Ui::Field(Field::MoveTime, v),
            ))
            .push(labelled(
                "Move only this occurrence",
                Ui::MoveOnce,
                Kind::Outline,
            ));
    }
    form.push(value(s, F::Unit, "Measurement unit", "Optional, e.g. mL"))
        .push(
            row![
                value(s, F::Amount, "Scaled units", "1"),
                value(s, F::Scale, "Decimal places", "0–6")
            ]
            .spacing(8),
        )
        .push(small(
            "For 1.25 L use 125 scaled units with 2 decimal places.",
        ))
        .into()
}

/// Keyboard accessible alternative to a strip of unlabeled dots. Selecting a
/// day reveals resolved clock changes, exceptions and deferred delivery times.
fn forecast(week: &sillok_forms::preview::Week) -> View<'_> {
    let mut panel = column![heading("Next seven days", 14)].spacing(6);
    let selected = week
        .selected
        .or_else(|| week.days.iter().position(|day| day.slots > 0));
    if !week.days.is_empty() {
        let mut days = Row::new().spacing(4);
        for (index, day) in week.days.iter().enumerate() {
            let count = if day.slots == 0 {
                "·".to_owned()
            } else {
                day.slots.to_string()
            };
            let kind = if Some(index) == selected {
                Kind::Active
            } else if day.slots == 0 {
                Kind::Muted
            } else {
                Kind::Outline
            };
            days = days.push(
                labelled(
                    format!("{}\n{count}", day.date.strftime("%a")),
                    Ui::PreviewDay(index),
                    kind,
                )
                .padding([6, 4]),
            );
        }
        panel = panel
            .push(small(week.cadence.as_str()))
            .push(days.wrap().vertical_spacing(3));
        if let Some(day) = selected.and_then(|i| week.days.get(i)) {
            panel = panel.push(small(day.describe()));
        }
    }
    if let Some(note) = week.note.as_deref() {
        panel = panel.push(small(note));
    }
    panel.into()
}
