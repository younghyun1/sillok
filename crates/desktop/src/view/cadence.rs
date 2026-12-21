//! Keep the common schedule choices and the next editable reminder visible.
use crate::{
    access::widgets::button,
    app::{
        events::Ui,
        model::App,
        times::{Edit, FIELDS},
    },
    controls::{
        parts::*,
        styles::{self, Kind},
    },
    icon,
};
use iced::{
    Center, Fill,
    widget::{Row, column, row, text},
};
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
    let count = times.split(',').take(FIELDS.len() + 1).count();
    let bulk = count > FIELDS.len();
    let label = if single {
        "First time"
    } else if bulk {
        "Local times"
    } else if count > 1 {
        "Time 1"
    } else {
        "Time"
    };
    let first: View = if single || bulk {
        named(
            label,
            if single { "09:00" } else { "09:00, 15:00" },
            times,
            |raw| Ui::Rule(F::Times, raw),
        )
        .id("times")
        .into()
    } else {
        let first = match times.split_once(',') {
            Some((value, _)) => value,
            None => times,
        };
        time_field(0, first, count > 1)
    };
    let mut form = column![
        options.wrap().vertical_spacing(5),
        row![
            field("Start date", "YYYY-MM-DD", s.get(F::Start), |raw| Ui::Rule(
                F::Start,
                raw
            )),
            column![small(label), first].spacing(5)
        ]
        .spacing(8),
    ]
    .spacing(10);
    if bulk && !single {
        form = form.push(small("Use a comma between times, like 08:00, 17:30."));
    } else if !single {
        for (index, value) in times.split(',').enumerate().skip(1) {
            form = form.push(
                row![
                    small(FIELDS[index].1).width(64),
                    time_field(index, value, true)
                ]
                .align_y(Center)
                .spacing(6),
            );
        }
        if count < FIELDS.len() {
            form = form.push(
                row![
                    action(
                        icon::plus(),
                        "Add time",
                        Ui::EditTime(Edit::Add),
                        Kind::Quiet
                    ),
                    small("Or paste times separated by commas.")
                ]
                .align_y(Center)
                .spacing(4),
            );
        } else {
            form = form.push(small("Paste a comma-separated list to add more times."));
        }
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

/// Keep a stable focus target as the number of reminder inputs changes.
fn time_field(index: usize, raw: &str, removable: bool) -> View<'_> {
    let (id, label) = FIELDS[index];
    let input = named(label, "HH:MM", raw.trim(), move |value| {
        Ui::EditTime(Edit::Input(index, value))
    })
    .id(id);
    let mut entry = row![input].align_y(Center).spacing(4);
    if removable {
        entry = entry.push(contextual(
            icon::x(),
            "Remove time",
            label,
            Ui::EditTime(Edit::Remove(index)),
        ));
    }
    entry.into()
}

/// The weekday bitset always starts on Monday, independent of its visual order.
pub(super) fn weekdays<'a>(app: &App, s: &Schedule) -> View<'a> {
    let mut days = Row::new().spacing(4);
    for i in 0..7u8 {
        let day = if app.preferences.sunday {
            (i + 6) % 7
        } else {
            i
        };
        let name = [
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
            "Sunday",
        ][day as usize];
        let active = s.days & (1 << day) != 0;
        let (mark, kind) = if active {
            (icon::check(), Kind::Active)
        } else {
            (icon::circle(), Kind::Outline)
        };
        // A choice must keep its position when its state changes.
        days = days.push(
            button(
                column![text(&name[..2]).size(13), mark.size(12)]
                    .width(Fill)
                    .align_x(Center)
                    .spacing(3),
            )
            .name(name)
            .toggle(active)
            .padding([6, 1])
            .width(Fill)
            .style(styles::button(kind))
            .on_press(Ui::Weekday(day)),
        );
    }
    let quick = row![
        choice("Weekdays", s.days == 31, Ui::DayMask(31)),
        choice("Weekend", s.days == 96, Ui::DayMask(96)),
        choice("Every day", s.days == 127, Ui::DayMask(127))
    ]
    .spacing(5);
    column![days, quick.wrap().vertical_spacing(4)]
        .spacing(6)
        .into()
}
