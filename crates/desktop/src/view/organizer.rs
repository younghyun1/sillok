//! Category and view management. Saved predicates use typed inputs rather than query strings.

use crate::{
    app::{catalog::CatalogEdit as Edit, events::Ui, model::App},
    controls::{parts::*, styles::Kind},
    icon,
};
use iced::widget::{Row, column, row, rule};
use sillok_core::client::Ref;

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
    body = body.push(field("Sort order", "0", &form.order, |s| {
        Ui::Organize(Edit::Order(s))
    }));
    if state
        .archives
        .iter()
        .any(|a| a.scope.archive == archive && a.kind == "shared")
    {
        body = body.push(small("Everyone in this shared list can see the changes."));
    }
    if form.filter {
        body = body.push(super::criteria::filters(app, archive));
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
    if form.confirm {
        body=body.push(small(if form.filter{"Removing a view keeps all tasks in place."}else{
            "Tasks stay in place. Child categories move up one level. Views that use this category will need repair."
        }));
    }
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
