//! Explicit review steps for bulk changes, retraction, plaintext export and locking.

use super::library;
use crate::{
    app::{
        events::{Bulk, Panel, Ui},
        model::App,
    },
    controls::{parts::*, styles::Kind},
    icon,
};
use iced::widget::{Column, Row, column, row, rule};
use sillok_core::client::Ref;
use sillok_forms::edit::Field;

/// A selection cannot silently span archives or change with pagination.
pub fn bulk(app: &App) -> View<'_> {
    let mut form = column![panel_title("Edit selection")].spacing(16);
    let Some(first) = app.bulk.first() else {
        return form.push(small("Select at least one row.")).into();
    };
    if app.bulk.iter().any(|key| key.archive != first.archive) {
        return form
            .push(small(
                "Select tasks in a single archive to make an atomic change.",
            ))
            .into();
    }
    let archive = first.archive;
    form = form.push(heading(
        format!(
            "{} selected in {}",
            app.bulk.len(),
            library::archive(app, archive)
        ),
        16,
    ));
    for key in &app.bulk {
        if let Some(card) = app.card(*key) {
            form = form.push(small(card.title.as_str()));
        }
    }
    form = form
        .push(rule::horizontal(1))
        .push(action(
            icon::check_check(),
            "Complete tasks",
            Ui::Bulk(Bulk::Complete),
            Kind::Primary,
        ))
        .push(field(
            "Due date",
            "YYYY-MM-DD, leave empty to clear",
            &app.bulk_date,
            |v| Ui::Field(Field::BulkDate, v),
        ))
        .push(labelled(
            "Apply due date",
            Ui::Bulk(Bulk::Due),
            Kind::Outline,
        ));
    let mut groups = Row::new().spacing(7);
    if let Some(state) = &app.session {
        for (_, _, category) in state.catalog.groups.iter().filter(|g| g.0 == archive) {
            groups = groups.push(labelled(
                category.name.as_ref(),
                Ui::Bulk(Bulk::Attach(category.id)),
                Kind::Outline,
            ));
        }
    }
    let mut parents = row![labelled(
        "No parent",
        Ui::Bulk(Bulk::Move(None)),
        Kind::Outline
    )]
    .spacing(6);
    if let Some(page) = &app.page {
        for row in page
            .items
            .iter()
            .filter(|r| r.key.archive == archive && r.objective && !app.bulk.contains(&r.key))
        {
            parents = parents.push(labelled(
                row.title.as_str(),
                Ui::Bulk(Bulk::Move(Some(row.key.item))),
                Kind::Outline,
            ));
        }
    }
    form.push(heading("Add a category",15)).push(groups.wrap().vertical_spacing(6))
        .push(heading("Move to an objective",15)).push(parents.wrap().vertical_spacing(6))
        .push(rule::horizontal(1)).push(small("Moving these items to Trash cancels their scheduled alerts. Children keep their status and become roots. History is retained."))
        .push(action(icon::trash_2(),"Move selection to Trash",Ui::Bulk(Bulk::Trash),Kind::Danger)).into()
}

/// Keep prompts short and specific to the actual operation.
pub fn confirm(app: &App) -> View<'_> {
    let body: Column<'_, Ui> = match app.panel {
        Panel::ConfirmLock => column![
            panel_title("Lock vault"),
            small(
                "The helper will stop syncing and scheduling reminders. Existing system notifications may remain until dismissed. Unlock to resume."
            ),
            action(
                icon::lock_keyhole(),
                "Lock vault",
                Ui::ConfirmLock,
                Kind::Primary
            )
        ],
        Panel::Export => column![
            panel_title("Copy daily totals"),
            small(
                "Daily dates, counts and timing totals will leave the vault as unencrypted CSV. Other apps and clipboard history may keep a copy."
            ),
            labelled("Copy unencrypted CSV", Ui::ConfirmExport, Kind::Primary)
        ],
        _ => {
            let Some(form) = &app.editor else {
                return panel_title("Choose an item");
            };
            let Ref { archive, .. } = form.key;
            let mut body = column![
                panel_title("Move to Trash"),
                heading(form.item.title.as_str(), 17),
                small(format!(
                    "Visible in {}. Retraction cancels scheduled reminders. Restoring requires enabling them again. History and backups retain the original.",
                    library::archive(app, archive)
                ))
            ];
            if let Some(prior) = &form.prior
                && prior.children > 0
            {
                body = body.push(small(format!(
                    "{} children keep their own status and become roots.",
                    prior.children
                )));
            }
            body.push(field(
                "Reason",
                "Why is it being removed?",
                &form.reason,
                |s| Ui::Field(Field::Reason, s),
            ))
            .push(action(
                icon::trash_2(),
                "Move to Trash",
                Ui::Delete,
                Kind::Danger,
            ))
        }
    };
    body.push(labelled("Cancel", Ui::Back, Kind::Outline))
        .spacing(15)
        .into()
}
