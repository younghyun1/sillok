//! Compose saved conditions inside the selected archive.
use super::library;
use crate::{
    app::{catalog::CatalogEdit as Edit, events::Ui, model::App},
    controls::{parts::*, styles::Kind, time},
    icon,
};
use iced::widget::{Column, Row, column, row};
use sillok_core::{
    task::{Kind as ItemKind, Status},
    view::{Frequency as F, Grouping, Predicate as P},
};
use uuid::Uuid;
/// Conjunction, disjunction and exclusion have separate lists and remain editable.
pub(super) fn filters(app: &App, archive: Uuid) -> View<'_> {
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
            let caption = match test {
                P::Archive(id) => format!("{label} · {}", library::archive(app, *id)),
                P::Category(id) => match app.session.as_ref().and_then(|s| {
                    s.catalog
                        .groups
                        .iter()
                        .find(|g| g.0 == archive && g.2.id == *id)
                }) {
                    Some((_, _, category)) => format!("{label} · {}", category.name),
                    None => format!("{label} · Removed category"),
                },
                P::Tag(tag) => format!("{label} · #{tag}"),
                _ => format!("{label} · {test:?}"),
            };
            conditions = conditions.push(action(
                icon::x(),
                caption,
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
    options = options
        .push(add("Task", P::Kind(ItemKind::Task)))
        .push(add("Objective", P::Kind(ItemKind::Objective)));
    if let Some(page) = &app.page {
        for card in page
            .items
            .iter()
            .filter(|row| row.key.archive == archive && row.objective && !row.trashed)
        {
            options = options.push(add(
                format!("Under {}", card.title),
                P::Parent(card.key.item),
            ));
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
        row![
            input("Repository path", &form.repository, |s| Ui::Organize(
                Edit::Repository(s)
            )),
            add("Add repository", P::Repository(form.repository.clone()))
        ]
        .spacing(8),
        row![
            field("Due from", "YYYY-MM-DD", &form.from, |s| Ui::Organize(
                Edit::From(s)
            )),
            field(
                "Due through",
                "YYYY-MM-DD",
                &form.through,
                |s| Ui::Organize(Edit::Through(s))
            ),
            labelled("Add range", Ui::Organize(Edit::AddDue), Kind::Outline)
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
