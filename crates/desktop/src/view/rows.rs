//! Virtual row geometry and accessible completion controls.

use super::library;
use crate::{
    access::widgets::button,
    app::{
        events::{Action, Ui},
        model::App,
    },
    controls::{
        palette::decoration,
        parts::*,
        styles::{self, Kind},
        time,
    },
    icon,
};
use iced::{
    Center, Fill,
    widget::{Column, Row, container, space, text},
};
use sillok_core::{
    client::{Card, Page},
    task::Status,
};

/// Build only visible rows plus two on either side. The spacers keep the scroll extent stable.
pub(super) fn list<'a>(app: &'a App, page: &'a Page) -> View<'a> {
    let height = app.row_height();
    let size = page.items.len();
    use crate::app::viewport::{HEADER, at, top};
    let first = at(page, height, app.offset).saturating_sub(2);
    let end = (first + (app.size.height / height).ceil() as usize + 4).min(size);
    let mut items = Column::with_capacity((end - first) * 2 + 2).width(Fill);
    if first > 0 {
        items = items.push(space::vertical().height(top(page, height, first)));
    }
    for card in &page.items[first..end] {
        if let Some(title) = &card.section {
            items = items.push(
                container(heading(title.as_str(), 13))
                    .height(HEADER)
                    .align_y(Center)
                    .clip(true),
            );
        }
        items = items.push(entry(app, card));
    }
    if end < size {
        items =
            items.push(space::vertical().height(top(page, height, size) - top(page, height, end)));
    }
    scrollable(items)
        .id("items")
        .height(Fill)
        .on_scroll(|v| Ui::Scrolled(v.absolute_offset().y))
        .into()
}

/// Stable identity keeps keyboard selection independent of sort order.
fn entry<'a>(app: &'a App, card: &'a Card) -> View<'a> {
    let key = card.key;
    let ink = app.ink();
    let recorded = card.scheduled && card.next.is_none() && card.recorded() > 0;
    let checked =
        recorded || (!card.scheduled && card.completed) || app.motion.completing == Some(key);
    let mark = if card.trashed {
        icon::trash_2()
    } else if checked {
        icon::circle_check()
    } else if card.objective {
        icon::flag()
    } else {
        icon::circle()
    };
    let enabled = if card.scheduled {
        !card.trashed && card.next.is_some_and(|slot| slot.open())
    } else {
        card.editable && !card.trashed
    };
    let mut line = Row::new().spacing(6).align_y(Center);
    let hit = button(
        container(
            mark.size(18)
                .color(if checked { ink.accent } else { ink.soft }),
        )
        .center(30),
    )
    .padding(0)
    .style(styles::button(Kind::Quiet))
    .name(if recorded {
        "Checked in"
    } else if card.scheduled {
        "Check in"
    } else if card.completed {
        "Reopen"
    } else {
        "Complete"
    })
    .context(&card.title)
    .toggle(checked)
    .on_press_maybe(enabled.then(|| match card.next {
        Some(v) => Ui::Slot(Box::new(v), Action::Done),
        None => Ui::Toggle(key),
    }));
    line = line.push(hit);
    if !card.icon.is_empty() {
        line = line.push(
            text(card.icon.as_str())
                .size(15)
                .color_maybe(card.accent.map(decoration)),
        );
    } else if let Some(accent) = card.accent {
        line = line.push(icon::tag().size(13).color(decoration(accent)));
    }
    let wrapped = app.row_height() > 40.;
    let title = text(card.title.as_str())
        .size(15)
        .wrapping(if wrapped {
            text::Wrapping::WordOrGlyph
        } else {
            text::Wrapping::None
        })
        .width(Fill);
    let title = if wrapped {
        title.height(38).align_y(Center)
    } else {
        title
    };
    let select = if app.shift {
        Ui::SelectRange(key)
    } else if !app.bulk.is_empty() {
        Ui::Select(key)
    } else {
        Ui::Open(key)
    };
    line = line.push(
        button(title)
            .width(Fill)
            .padding([5, 2])
            .clip(true)
            .style(styles::button(Kind::Quiet))
            .on_press(select),
    );
    if let Some(slot) = &card.next {
        let when = slot.list_time();
        let date = app.zone.to_datetime(when).date();
        let time = if date == app.query.date {
            time::clock(app, when)
        } else {
            date.strftime("%-d %b").to_string()
        };
        if when > app.now
            && matches!(
                slot.outcome,
                Some(sillok_core::action::Outcome::Snooze { .. })
            )
        {
            line = line.push(icon::timer().size(14).color(ink.soft));
        }
        line = line.push(small(time));
    } else if let Some(due) = card.due {
        line = line.push(
            small(due.strftime("%-d %b").to_string())
                .color_maybe((due < app.today() && !card.completed).then_some(ink.danger)),
        );
    }
    if app.size.width >= 660. {
        if card.recurring && !card.trashed {
            line = line.push(contextual(
                icon::repeat_2(),
                "Chore check-ins",
                &card.title,
                Ui::Trend(key),
            ));
        }
        if card.alert && card.muted {
            line = line.push(icon::bell_off().size(13).color(ink.soft));
        }
        if card.status == Status::Blocked {
            line = line.push(small("Blocked").color(ink.warning));
        }
        if app.query.archive.is_none() && app.size.width > 1100. {
            line = line.push(
                small(library::archive(app, key.archive))
                    .wrapping(text::Wrapping::None)
                    .width(72),
            );
        }
    }
    let selected = app.bulk.contains(&key);
    let select = if selected {
        icon::check()
    } else {
        icon::ellipsis()
    };
    let on = if app.shift {
        Ui::SelectRange(key)
    } else {
        Ui::Select(key)
    };
    line = line.push(contextual(
        select,
        if selected {
            "Deselect"
        } else {
            "Select for bulk edit"
        },
        &card.title,
        on,
    ));
    let row = container(line)
        .width(Fill)
        .height(app.row_height() * app.motion.height(key))
        .align_y(Center)
        .clip(true);
    if app.selected == Some(key) || selected {
        row.style(styles::selection).into()
    } else {
        row.into()
    }
}
