//! Category and view management. Saved predicates use typed inputs rather than query strings.

use super::library;
use crate::{
    app::{catalog::CatalogEdit as Edit, events::Ui, model::App},
    controls::{parts::*, styles::Kind, time},
    icon,
};
use iced::widget::{Column, Row, column, row, rule};
use sillok_core::{
    client::Ref,
    task::Status,
    view::{Frequency as F, Grouping, Predicate as P},
};
use uuid::Uuid;

/// Keep organizer navigation within an explicit destination.
pub fn view(app: &App) -> View<'_> {
    let form = &app.organizer;
    let Some(state) = &app.session else {
        return panel_title("Organize");
    };
    let archive = match form.archive {
        Some(value) => value,
        None => app.target(),
    };
    let mut scopes = Row::new().spacing(6);
    for available in &state.archives {
        let target = available.scope.archive;
        scopes = scopes.push(choice(
            available.name.as_str(),
            target == archive,
            Ui::Organize(Edit::Archive(target)),
        ));
    }
    let mut body = column![
        panel_title("Organize"),
        scopes.wrap().vertical_spacing(6),
        rule::horizontal(1)
    ]
    .spacing(14);
    let mut existing = Row::new().spacing(6);
    for (_, _, group) in state.catalog.groups.iter().filter(|g| g.0 == archive) {
        let key = Ref {
            archive,
            item: group.id,
        };
        existing = existing.push(action(
            icon::tag(),
            group.name.as_ref(),
            Ui::Organize(Edit::Edit(key, false)),
            Kind::Outline,
        ));
    }
    for (_, _, view) in state.catalog.views.iter().filter(|v| v.0 == archive) {
        let key = Ref {
            archive,
            item: view.id,
        };
        existing = existing.push(action(
            icon::list_filter(),
            view.name.as_ref(),
            Ui::Organize(Edit::Edit(key, true)),
            Kind::Outline,
        ));
    }
    body = body
        .push(existing.wrap().vertical_spacing(5))
        .push(
            row![
                choice(
                    "New category",
                    form.base.is_none() && !form.filter,
                    Ui::Organize(Edit::New(false))
                ),
                choice(
                    "New view",
                    form.base.is_none() && form.filter,
                    Ui::Organize(Edit::New(true))
                )
            ]
            .spacing(8)
            .wrap(),
        )
        .push(field("Name", "Daily work", &form.name, |s| {
            Ui::Organize(Edit::Name(s))
        }));
    if form.filter {
        body = body.push(filters(app, archive));
    } else {
        body = body.push(
            row![
                field("Symbol", "Optional", &form.icon, |s| Ui::Organize(
                    Edit::Icon(s)
                )),
                field("Accent", "#12665C", &form.color, |s| Ui::Organize(
                    Edit::Color(s)
                ))
            ]
            .spacing(8),
        );
        let mut parents = row![choice(
            "No parent",
            form.parent.is_none(),
            Ui::Organize(Edit::Parent(None))
        )]
        .spacing(6);
        for (_, _, category) in state
            .catalog
            .groups
            .iter()
            .filter(|g| g.0 == archive && Some(g.2.id) != form.id)
        {
            parents = parents.push(choice(
                category.name.as_ref(),
                form.parent == Some(category.id),
                Ui::Organize(Edit::Parent(Some(category.id))),
            ));
        }
        body = body
            .push(small("Parent category"))
            .push(parents.wrap().vertical_spacing(6));
    }
    body = body.push(action(
        icon::check(),
        "Save",
        Ui::Organize(Edit::Apply),
        Kind::Primary,
    ));
    if form.base.is_some() {
        body = body.push(labelled(
            if form.confirm {
                "Confirm removal"
            } else {
                "Remove"
            },
            Ui::Organize(Edit::RemoveDefinition),
            Kind::Danger,
        ));
    }
    body.into()
}

/// Conjunction, disjunction and exclusion have separate lists and remain editable.
fn filters(app: &App, archive: Uuid) -> View<'_> {
    let form = &app.organizer;
    let mut clauses = Row::new().spacing(6);
    let mut conditions = Column::new().spacing(4);
    for (n, label) in ["All", "Any", "Exclude"].into_iter().enumerate() {
        clauses = clauses.push(choice(
            label,
            form.clause == n as u8,
            Ui::Organize(Edit::Clause(n as u8)),
        ));
        for (index, test) in form.terms[n].iter().enumerate() {
            let name = match test {
                P::Archive(id) => library::archive(app, *id).to_string(),
                P::Category(id) => match app
                    .session
                    .as_ref()
                    .and_then(|s| s.catalog.groups.iter().find(|g| g.2.id == *id))
                {
                    Some((_, _, category)) => category.name.to_string(),
                    None => "Removed category".into(),
                },
                P::Tag(tag) => format!("#{tag}"),
                _ => format!("{test:?}"),
            };
            conditions = conditions.push(action(
                icon::x(),
                format!("{label} · {name}"),
                Ui::Organize(Edit::Remove(n as u8, index)),
                Kind::Muted,
            ));
        }
    }
    let mut options = row![add("Recurring", P::Recurring)].spacing(6);
    for value in [
        F::Daily,
        F::Weekly,
        F::Hourly,
        F::Monthly,
        F::Yearly,
        F::Elapsed,
        F::After,
        F::Once,
        F::Goal,
    ] {
        options = options.push(add(format!("{value:?}"), P::Frequency(value)));
    }
    for status in [
        Status::Open,
        Status::Active,
        Status::Blocked,
        Status::Completed,
    ] {
        options = options.push(add(time::status(status), P::Status(status)));
    }
    if let Some(state) = &app.session {
        for (_, _, category) in state.catalog.groups.iter().filter(|g| g.0 == archive) {
            options = options.push(add(category.name.as_ref(), P::Category(category.id)));
        }
        if state.personal == archive {
            for a in &state.archives {
                options = options.push(add(a.name.as_str(), P::Archive(a.scope.archive)));
            }
        }
    }
    let mut grouping = Row::new().spacing(6);
    for group in [
        Grouping::None,
        Grouping::Archive,
        Grouping::Parent,
        Grouping::Day,
        Grouping::Status,
    ] {
        grouping = grouping.push(choice(
            format!("{group:?}"),
            form.group == Some(group),
            Ui::Organize(Edit::Group(group)),
        ));
    }
    column![
        conditions,
        clauses.wrap().vertical_spacing(4),
        options.wrap().vertical_spacing(6),
        row![
            input("Tag", &form.tag, |s| Ui::Organize(Edit::Tag(s))),
            add("Add tag", P::Tag(form.tag.clone()))
        ]
        .spacing(8),
        small("Group by"),
        grouping.wrap().vertical_spacing(5),
        switch("Compact view", form.compact, Ui::Organize(Edit::Compact))
    ]
    .spacing(10)
    .into()
}

/// One tap adds one typed predicate to the chosen clause.
fn add<'a>(label: impl iced::widget::text::IntoFragment<'a>, test: P) -> Press<'a> {
    labelled(label, Ui::Organize(Edit::Condition(test)), Kind::Outline)
}
