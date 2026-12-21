//! Form and ledger for a selected task, objective or schedule.

use super::{
    activity::{copy, history, info},
    rules,
};
use crate::{
    app::{events::Ui, model::App},
    controls::{
        parts::*,
        styles::{self, Kind},
        time,
    },
    icon,
};
use iced::{
    Center, Fill,
    widget::{Column, Row, column, container, row, space, text},
};
use sillok_core::{policy::Class, task::Status};
use sillok_forms::edit::{Creation, Editor, Field};

/// One editor doubles as an inspector and a narrow single-column screen.
pub fn view(app: &App) -> View<'_> {
    let Some(form) = &app.editor else {
        return container(column![panel_title("Details"), small("Reading item…")].spacing(16))
            .padding(22)
            .width(Fill)
            .into();
    };
    let trashed = form.prior.as_ref().is_some_and(|d| d.reason.is_some());
    let editable = app
        .archive(form.key.archive)
        .is_some_and(|a| a.role.allows(Class::Edit));
    let title = if form.conflict.is_some() {
        "Review changes"
    } else if trashed {
        "In Trash"
    } else if form.base.is_some() {
        "Details"
    } else if form.creation == Creation::Chore {
        "New chore"
    } else {
        "New entry"
    };
    let mut layout = column![panel_title(title)].spacing(14).height(Fill);
    let mut fields = Column::new().width(Fill).spacing(13);
    if let Some(other) = &form.conflict {
        fields = fields
            .push(heading("Current version", 15))
            .push(text(other.item.title.as_str()).size(15));
        if let Some(prior) = form.prior.as_deref() {
            for value in sillok_forms::review::changes(prior, other) {
                fields = fields.push(small(value));
            }
        }
        fields=fields.push(small("The form below contains your proposed changes. Review any differences before deciding."))
            .push(row![labelled("Use current",Ui::AcceptLatest,Kind::Outline),labelled("Keep proposed",Ui::KeepProposed,Kind::Active)].spacing(7).wrap());
    }
    if form.base.is_some() {
        fields = fields.push(info(app, form));
    }
    if editable && !trashed {
        fields = fields.push(editor(app, form));
    } else {
        fields = fields.push(heading(form.item.title.as_str(), 18));
        if !form.note.is_empty() {
            fields = fields
                .push(small("Body"))
                .push(text(form.note.as_str()).size(14));
        }
        if !editable {
            fields = fields.push(small("Your archive role does not allow editing."));
        }
    }
    if form.base.is_some() {
        fields = fields.push(history(app));
        if !trashed {
            fields = fields.push(copy(app, form));
        }
    }
    layout = layout.push(scrollable(container(fields).padding([0, 6])).height(Fill));
    if editable {
        let mut actions = Row::new().align_y(Center).spacing(6);
        if trashed {
            actions = actions.push(labelled(
                "Restore without reminders",
                Ui::Restore,
                Kind::Primary,
            ));
        } else {
            if form.base.is_some() {
                actions = actions.push(glyph(icon::trash_2(), "Move to Trash", Ui::Delete));
            }
            actions = actions
                .push(labelled("Discard", Ui::Discard, Kind::Muted))
                .push(space::horizontal());
            if form.conflict.is_none() {
                actions = actions.push(action(
                    icon::check(),
                    if app.busy { "Saving…" } else { "Save" },
                    Ui::Save,
                    Kind::Primary,
                ));
            }
        }
        layout = layout.push(actions);
    }
    let pad = if app.size.width < 500. { 12. } else { 18. };
    let slide = if app.motion.inspector {
        (1. - app.motion.progress).powi(3) * 14.
    } else {
        0.
    };
    container(layout)
        .padding(iced::Padding {
            top: pad + slide,
            right: pad,
            bottom: pad,
            left: pad,
        })
        .height(Fill)
        .width(Fill)
        .style(styles::surface)
        .into()
}

/// Task fields and the explicit audience for creation.
fn editor<'a>(app: &'a App, form: &'a Editor) -> View<'a> {
    let mut body = Column::new().spacing(12);
    if form.base.is_none() {
        let mut scope = Row::new().spacing(6);
        if let Some(state) = &app.session {
            for archive in state.archives.iter().filter(|a| a.role.allows(Class::Edit)) {
                let id = archive.scope.archive;
                scope = scope.push(choice(
                    archive.name.as_str(),
                    id == form.key.archive,
                    Ui::Target(id),
                ));
            }
        }
        body = body
            .push(small("Save to"))
            .push(scope.wrap().vertical_spacing(4));
    }
    if app
        .archive(form.key.archive)
        .is_some_and(|a| a.kind == "shared")
    {
        body = body.push(
            small("Everyone with access to this shared list can read the new content.")
                .color(app.ink().warning),
        );
    }
    let mut kinds = Row::new().spacing(5);
    if form.base.is_none() || form.creation != Creation::Objective {
        for kind in [
            Creation::Task,
            Creation::Chore,
            Creation::Log,
            Creation::Objective,
        ] {
            if form.base.is_some() && matches!(kind, Creation::Log | Creation::Objective) {
                continue;
            }
            kinds = kinds.push(choice(kind.label(), form.creation == kind, Ui::Kind(kind)));
        }
        body = body.push(kinds.wrap().vertical_spacing(5));
    }
    let chore = form.creation == Creation::Chore;
    let hint = if chore {
        "Stretch after breakfast"
    } else {
        "What needs doing?"
    };
    body = body.push(
        column![
            small("Title"),
            named("Title", hint, &form.item.title, |s| Ui::Field(
                Field::Title,
                s
            ))
            .id("title")
            .on_submit(if chore { Ui::FocusTimes } else { Ui::Save })
        ]
        .spacing(5),
    );
    let used = form.note.chars().count();
    let mut body_label = row![small("Body")].align_y(Center);
    if used > 1536 {
        body_label = body_label
            .push(space::horizontal())
            .push(small(format!("{used} / 2048")));
    }
    body = body.push(
        column![
            body_label,
            iced::widget::text_editor(&app.body)
                .id("body")
                .style(styles::body)
                .placeholder("Add details, steps or context…")
                .on_action(Ui::Body)
                .key_binding(crate::app::body::binding)
                .size(14)
                .padding(10)
                .height(if app.size.height < 640. { 84. } else { 112. })
                .wrapping(text::Wrapping::WordOrGlyph)
        ]
        .spacing(5),
    );
    if chore {
        if form.base.is_none() {
            body = body.push(small("Link one small action to something you already do."));
        }
        body = body
            .push(rules::view(app, form))
            .push(heading("Details", 16));
    } else {
        let mut statuses = Row::new().spacing(5);
        for status in [
            Status::Open,
            Status::Active,
            Status::Blocked,
            Status::Completed,
        ] {
            statuses = statuses.push(choice(
                time::status(status),
                form.item.status == status,
                Ui::Status(status),
            ));
        }
        body = body.push(statuses.wrap().vertical_spacing(4));
    }
    if !chore || !form.date.is_empty() {
        body = body.push(super::dates::field_for(
            crate::app::dates::Target::Due,
            &form.date,
        ));
    }
    body = body
        .push(field("Purpose", "Why this matters", &form.purpose, |v| {
            Ui::Field(Field::Purpose, v)
        }))
        .push(field("Tags", "Separate with commas", &form.tags, |v| {
            Ui::Field(Field::Tags, v)
        }))
        .push(
            row![
                field("Symbol", "Optional", &form.item.icon, |v| Ui::Field(
                    Field::Icon,
                    v
                )),
                field("Accent", "#12665C", &form.accent, |v| Ui::Field(
                    Field::Accent,
                    v
                ))
            ]
            .spacing(8),
        );
    body.push(relationships(app, form)).into()
}

/// Choose an existing parent without permitting a cross-archive link.
fn relationships<'a>(app: &'a App, form: &'a Editor) -> View<'a> {
    let mut body = column![super::parents::view(app, Some(&form.parent))].spacing(8);
    if let Some(state) = &app.session {
        let mut tags = Row::new().spacing(6);
        for (_, _, group) in state
            .catalog
            .groups
            .iter()
            .filter(|g| g.0 == form.key.archive)
        {
            tags = tags.push(choice(
                group.name.as_ref(),
                form.item.categories.contains(&group.id),
                Ui::Category(group.id),
            ));
        }
        body = body
            .push(small("Categories"))
            .push(tags.wrap().vertical_spacing(4))
            .push(action(
                icon::plus(),
                "Organize categories",
                Ui::Panel(crate::app::events::Panel::Organize),
                Kind::Muted,
            ));
    }
    body.into()
}
