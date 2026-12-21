//! Shortcuts only change visible schedule fields. Replacing several times always requires editing them.
use crate::{
    app::{events::Ui, model::App},
    controls::{parts::*, styles::Kind},
};
use iced::widget::{Row, column, row};
use sillok_forms::{
    edit::Editor,
    schedule::{Preset, RuleField as F, Schedule},
};

/// Keep the common choices and the active preset in view when collapsed.
pub(super) fn chooser<'a>(app: &App, editor: &'a Editor) -> View<'a> {
    let s = &editor.schedule;
    let mut options = Row::new().spacing(5);
    for preset in Preset::ALL {
        if app.more_schedules
            || preset == s.preset
            || matches!(
                preset,
                Preset::Daily | Preset::Local | Preset::Weekly | Preset::DailyGoal
            )
        {
            options = options.push(choice(
                preset.label(),
                preset == s.preset,
                Ui::Preset(preset),
            ));
        }
    }
    options = options.push(labelled(
        if app.more_schedules {
            "Fewer schedules"
        } else {
            "More schedules"
        },
        Ui::MoreSchedules,
        Kind::Quiet,
    ));
    let times = s.get(F::Times);
    let single = matches!(
        s.preset,
        Preset::After | Preset::Interval | Preset::Once | Preset::Local
    );
    let label = if single { "First time" } else { "Local times" };
    let mut form = column![
        options.wrap().vertical_spacing(5),
        row![
            field("Start date", "YYYY-MM-DD", s.get(F::Start), |raw| Ui::Rule(
                F::Start,
                raw
            )),
            column![
                small(label),
                named(
                    label,
                    if single { "09:00" } else { "09:00, 15:00" },
                    times,
                    |raw| Ui::Rule(F::Times, raw)
                )
                .id("times")
            ]
            .spacing(5)
        ]
        .spacing(8),
    ]
    .spacing(10);
    if !single {
        form = form.push(small(
            "Use a comma between times. For example, 08:00, 17:30.",
        ));
    }
    if editor.base.is_none()
        && !times.contains(',')
        && matches!(s.preset, Preset::Daily | Preset::Weekly)
    {
        let mut quick = Row::new().spacing(5);
        for time in ["08:00", "12:30", "18:00", "21:00"] {
            quick = quick.push(choice(time, time == times, Ui::Rule(F::Times, time.into())));
        }
        form = form.push(quick.wrap().vertical_spacing(4));
    }
    form.into()
}

/// The weekday bitset always starts on Monday, independent of its visual order.
pub(super) fn weekdays<'a>(app: &App, s: &Schedule) -> View<'a> {
    let mut days = Row::new().spacing(5);
    for i in 0..7u8 {
        let day = if app.preferences.sunday {
            (i + 6) % 7
        } else {
            i
        };
        let label = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"][day as usize];
        days = days.push(choice(label, s.days & (1 << day) != 0, Ui::Weekday(day)));
    }
    let quick = row![
        choice("Weekdays", s.days == 31, Ui::Workdays(31)),
        choice("Weekend", s.days == 96, Ui::Workdays(96)),
        choice("Every day", s.days == 127, Ui::Workdays(127))
    ]
    .spacing(5);
    column![
        days.wrap().vertical_spacing(4),
        quick.wrap().vertical_spacing(4)
    ]
    .spacing(6)
    .into()
}
