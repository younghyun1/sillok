//! The effective time is visible before every commit.
use crate::{
    app::{events::Ui, model::App},
    controls::{parts::*, styles::Kind, time},
};
use iced::widget::{column, row};

pub fn view(app: &App) -> View<'_> {
    let mut body = column![panel_title("Snooze this reminder")].spacing(12);
    let Some((choice, bounds)) = app.delay.as_ref().and_then(|d| d.bounds.map(|b| (d, b))) else {
        return body.push(small("Checking the next time…")).into();
    };
    body = body.push(small(format!(
        "Scheduled for {} · {}",
        time::history(app, choice.at.slot.when),
        app.query.zone
    )));
    if bounds.constrained {
        body = body.push(
            small(format!(
                "The next schedule boundary is {}. Longer delays stop there.",
                time::history(app, bounds.through)
            ))
            .color(app.ink().warning),
        );
    } else {
        body = body.push(small("Choose a time within one week."));
    }
    let mut options = row![].spacing(8);
    let mut prior = None;
    for minutes in [5, 10, 30] {
        if let Ok(at) = bounds.preset(minutes)
            && prior != Some(at)
        {
            let label = if at == bounds.through {
                format!("Until {}", time::clock(app, at))
            } else {
                format!("{minutes} min · {}", time::clock(app, at))
            };
            options = options.push(labelled(
                label,
                Ui::DelayUntil(Some(minutes)),
                Kind::Outline,
            ));
            prior = Some(at);
        }
    }
    body.push(options.wrap().vertical_spacing(6))
        .push(heading("Custom time", 16))
        .push(
            input("YYYY-MM-DD HH:MM", &choice.custom, Ui::DelayText)
                .on_submit(Ui::DelayUntil(None)),
        )
        .push(
            row![
                labelled("Cancel", Ui::Back, Kind::Quiet),
                labelled("Snooze until then", Ui::DelayUntil(None), Kind::Primary)
            ]
            .spacing(8)
            .wrap(),
        )
        .into()
}
