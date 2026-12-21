//! Single-line labels with bounded, explicitly paged search results.
use crate::{
    access::widgets::button,
    app::{
        catalog::{CatalogEdit as Edit, Organizer},
        events::Ui,
        model::App,
        parents::Pick,
    },
    controls::{
        parts::*,
        styles::{self, Kind},
    },
    icon,
};
use iced::{
    Center, Fill,
    widget::{column, row, space, text},
};
use uuid::Uuid;

pub fn view<'a>(app: &'a App, current: Option<&'a str>) -> View<'a> {
    let picker = &app.parents;
    let parent = current.filter(|v| !v.is_empty());
    let bulk = current.is_none();
    let label = match (parent, &picker.page.selected) {
        (Some(id), Some(value)) if Uuid::parse_str(id) == Ok(value.id) => value.title.as_str(),
        (Some(_), _) if picker.loading => "Looking up parent…",
        (Some(id), _) => id,
        (None, _) if bulk => "Choose an objective",
        _ => "No parent",
    };
    let selector = button(
        row![
            text(label)
                .size(14)
                .width(Fill)
                .height(21)
                .wrapping(text::Wrapping::None),
            if picker.open {
                icon::x().size(16)
            } else {
                icon::search().size(16)
            }
        ]
        .align_y(Center)
        .spacing(6),
    )
    .padding([8, 10])
    .clip(true)
    .name("Choose parent objective")
    .context(label)
    .width(Fill)
    .style(styles::button(Kind::Outline))
    .on_press(Ui::Parent(Pick::Toggle));
    let mut line = row![selector].align_y(Center).spacing(5);
    if parent.is_some() || bulk {
        line = line.push(labelled(
            if bulk { "No parent" } else { "Clear" },
            Ui::Parent(Pick::Choose(None)),
            Kind::Muted,
        ));
    }
    let mut body = column![
        small(if bulk {
            "Move to an objective"
        } else {
            "Parent objective"
        }),
        line
    ]
    .spacing(6);
    if !picker.open {
        return body.into();
    }
    body = body
        .push(
            named(
                "Find a parent",
                "Search title or ID",
                &picker.text,
                |value| Ui::Parent(Pick::Filter(value)),
            )
            .id("find-parent"),
        )
        .push(choice(
            "Include completed",
            picker.completed,
            Ui::Parent(Pick::IncludeCompleted),
        ));
    if picker.loading {
        return body.push(small("Searching…")).into();
    }
    if picker.page.items.is_empty() {
        body = body.push(small("No matching objectives in this archive."));
    }
    for option in &picker.page.items {
        let mut line = row![
            text(option.title.as_str())
                .size(14)
                .width(Fill)
                .height(20)
                .wrapping(text::Wrapping::None)
        ]
        .align_y(Center)
        .spacing(8);
        if option.completed {
            line = line.push(small("Done").size(12));
        }
        let active = picker
            .page
            .selected
            .as_ref()
            .is_some_and(|s| s.id == option.id);
        if active {
            line = line.push(icon::check().size(15));
        }
        body = body.push(
            button(line)
                .width(Fill)
                .padding([6, 9])
                .clip(true)
                .name("Use parent")
                .context(&option.title)
                .toggle(active)
                .on_press(Ui::Parent(Pick::Choose(Some(option.id))))
                .style(styles::button(if active {
                    Kind::Active
                } else {
                    Kind::Quiet
                })),
        );
    }
    if picker.trail.number() > 1 || picker.page.next.is_some() {
        body = body.push(
            row![
                super::pager::step(
                    true,
                    false,
                    (!picker.trail.is_empty()).then_some(Ui::Parent(Pick::Previous))
                ),
                small(format!("Page {}", picker.trail.number())),
                space::horizontal(),
                super::pager::step(
                    false,
                    false,
                    picker.page.next.map(|_| Ui::Parent(Pick::Next))
                )
            ]
            .spacing(8)
            .align_y(Center),
        );
    }
    body.into()
}

/// Category labels already live in the catalog. Keep the collapsed control independent of its length.
pub fn category<'a>(
    form: &'a Organizer,
    archive: Uuid,
    catalog: &'a sillok_core::client::Catalog,
) -> View<'a> {
    let choices = catalog
        .groups
        .iter()
        .filter(|(id, _, group)| *id == archive && Some(group.id) != form.id);
    let label = match choices.clone().find(|(_, _, g)| Some(g.id) == form.parent) {
        Some((_, _, group)) => group.name.as_ref(),
        None => "Top level",
    };
    let mut body = column![small("Parent category")].spacing(5);
    let Some(query) = &form.parent_search else {
        return body
            .push(action(
                icon::search(),
                label,
                Ui::Organize(Edit::FilterParents(Some(String::new()))),
                Kind::Outline,
            ))
            .into();
    };
    let filter = query.to_lowercase();
    let mut matches = choices
        .filter(|(_, _, g)| filter.is_empty() || g.name.as_ref().to_lowercase().contains(&filter));
    let size = 6;
    let number = form
        .parent_page
        .min(matches.clone().count().saturating_sub(1) / size);
    body = body.push(
        row![
            named("Find a parent category", "Find category", query, |text| {
                Ui::Organize(Edit::FilterParents(Some(text)))
            }),
            glyph(
                icon::x(),
                "Close parent categories",
                Ui::Organize(Edit::FilterParents(None))
            )
        ]
        .align_y(Center)
        .spacing(4),
    );
    body = body.push(choice(
        "Top level",
        form.parent.is_none(),
        Ui::Organize(Edit::Parent(None)),
    ));
    for (_, _, group) in matches.by_ref().skip(number * size).take(size) {
        body = body.push(choice(
            group.name.as_ref(),
            form.parent == Some(group.id),
            Ui::Organize(Edit::Parent(Some(group.id))),
        ));
    }
    let more = matches.next().is_some();
    if number > 0 || more {
        let previous = number
            .checked_sub(1)
            .map(|n| Ui::Organize(Edit::PageParents(n)));
        let next = more.then_some(Ui::Organize(Edit::PageParents(number + 1)));
        body = body.push(
            row![
                super::pager::step(true, false, previous),
                small(format!("Page {}", number + 1)),
                super::pager::step(false, false, next)
            ]
            .spacing(8)
            .align_y(Center),
        );
    }
    body.into()
}
