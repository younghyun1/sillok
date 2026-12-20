//! One bounded page of losing edits. Acknowledgement never replays old alarms.
use crate::{
    app::{events::Ui, model::App},
    controls::{parts::*, styles::Kind, time},
};
use iced::widget::{column, row, rule, text};
use sillok_core::client::Ref;

/// The proposed and current titles remain visible together while reviewing a rename.
pub fn view(app: &App) -> View<'_> {
    let mut panel=column![
        panel_title("Changes to review"),
        small("These edits lost a conflict. Open the current task to make a new edit. Marking a change as reviewed clears it on this device and keeps the original history.")
    ].spacing(12);
    if app.reviews.is_empty() {
        panel = panel.push(heading("No changes waiting on this page", 16));
    }
    for entry in &app.reviews {
        let actor = if entry.mine { "You" } else { "Another member" };
        let mut actions = row![].spacing(7);
        if let Some(item) = entry.item {
            actions = actions.push(labelled(
                "Open current task",
                Ui::Open(Ref {
                    archive: entry.archive,
                    item,
                }),
                Kind::Outline,
            ));
        }
        actions = actions.push(labelled(
            "Mark reviewed",
            Ui::Reviewed(entry.archive, entry.operation),
            Kind::Muted,
        ));
        panel = panel
            .push(rule::horizontal(1))
            .push(small(format!(
                "{} · {actor} · {}",
                entry.name,
                time::history(app, entry.at)
            )))
            .push(heading(entry.label.as_str(), 16))
            .push(text(entry.proposed.as_str()).size(15));
        if let Some(title) = entry.title.as_deref() {
            panel = panel.push(small(format!("Current title · {title}")));
        }
        panel = panel.push(actions.wrap());
    }
    if app.reviews.len() == 20
        && let Some(last) = app.reviews.last()
    {
        panel = panel.push(labelled(
            "Earlier changes",
            Ui::Reviews(Some(last.sequence)),
            Kind::Outline,
        ));
    }
    if app.review_before.is_some() {
        panel = panel.push(labelled("Latest changes", Ui::Reviews(None), Kind::Outline));
    }
    panel.into()
}
