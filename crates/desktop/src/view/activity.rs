//! Inspector actions, bounded ledger history and the copy preview.

use super::library;
use crate::{
    app::{
        events::{Action, Ui},
        model::App,
    },
    controls::{parts::*, styles::Kind, time},
};
use iced::widget::{Row, column, row, rule, text};
use sillok_core::{client::Ref, policy::Class};
use sillok_forms::edit::{Editor, Field};

/// Recorded times and check-in actions refer to the selected series only.
pub(super) fn info<'a>(app: &'a App, form: &'a Editor) -> View<'a> {
    let mut meta = column![heading(library::archive(app, form.key.archive), 14)].spacing(8);
    if let Some(old) = &form.prior {
        if let Some(reason) = &old.reason {
            meta = meta.push(small(format!("Removed · {reason}")));
        }
        if let Some(path) = &old.repository {
            meta = meta.push(small(path.as_str()));
        }
        if old.plan.is_some()
            || app
                .session
                .as_ref()
                .is_some_and(|s| s.work == form.key.archive)
        {
            meta = meta.push(labelled("View trend", Ui::Trend(form.key), Kind::Outline));
        }
        if old.children > 0 {
            meta = meta.push(labelled(
                format!("{} children", old.children),
                Ui::Children(form.key),
                Kind::Active,
            ));
        }
        if !old.explanation.is_empty() {
            meta = meta.push(labelled(
                if app.explain {
                    "Hide reminder details"
                } else {
                    "Explain this reminder"
                },
                Ui::Explain,
                Kind::Outline,
            ));
            if app.explain {
                if app.muted {
                    meta = meta.push(small("This helper is muted. Planned alerts are suspended."));
                }
                for line in &old.explanation {
                    meta = meta.push(small(line.as_str()));
                }
            }
        }
        if let Some(plan) = &old.plan {
            if let Some(amount) = &plan.measure {
                meta = meta.push(field(
                    "Check-in amount in scaled units",
                    &amount.amount.to_string(),
                    &form.quantity,
                    |v| Ui::Field(Field::Quantity, v),
                ));
            }
            if let Some(slot) = app.card(form.key).and_then(|r| r.next) {
                meta = meta
                    .push(small(format!(
                        "Next · {}",
                        time::history(app, slot.slot.when)
                    )))
                    .push(
                        row![
                            labelled(
                                "Done",
                                Ui::Slot(Box::new(slot), Action::Done),
                                Kind::Primary
                            ),
                            labelled(
                                "Snooze 10m",
                                Ui::Slot(Box::new(slot), Action::Snooze(10)),
                                Kind::Outline
                            ),
                            labelled("Skip", Ui::Slot(Box::new(slot), Action::Skip), Kind::Muted)
                        ]
                        .spacing(4)
                        .wrap(),
                    );
            }
        }
    }
    meta.into()
}

/// History shows actor, actual time and conflicts without hydrating every payload.
pub(super) fn history(app: &App) -> View<'_> {
    let mut items = column![rule::horizontal(1), heading("Activity", 16)].spacing(10);
    for (_, entry) in &app.history {
        let actor = if app
            .session
            .as_ref()
            .is_some_and(|s| s.account == entry.author)
        {
            "You".into()
        } else {
            entry.author.to_string()
        };
        let label = if entry.conflict {
            format!("{} · conflict", entry.label)
        } else {
            entry.label.clone()
        };
        items = items.push(
            column![
                text(label).size(14),
                small(format!("{actor} · {}", time::history(app, entry.at)))
            ]
            .spacing(3),
        );
    }
    if app.more_history {
        items = items.push(labelled("Earlier activity", Ui::MoreHistory, Kind::Outline));
    }
    items.into()
}

/// A copy opens as a new draft with clear audience and omissions before any write.
pub(super) fn copy<'a>(app: &'a App, form: &Editor) -> View<'a> {
    let Ref { archive, .. } = form.key;
    let mut choices = Row::new().spacing(5);
    if let Some(state) = &app.session {
        for target in state
            .archives
            .iter()
            .filter(|a| a.role.allows(Class::Edit) && a.scope.archive != archive)
        {
            choices = choices.push(labelled(
                target.name.as_str(),
                Ui::Copy(target.scope.archive),
                Kind::Outline,
            ));
        }
    }
    column![
        small("Preview a copy without parent, categories, history or active reminders"),
        choices.wrap().vertical_spacing(4)
    ]
    .spacing(8)
    .into()
}
