//! Small, shared widget constructors. Label strings borrow application state for one frame.

use super::{
    palette::colors,
    styles::{self, Kind},
};
use crate::{
    access::widgets::{Input, button},
    app::{events::Ui, model::App},
    icon,
};
use iced::{
    Center, Element, Fill, Font, font,
    widget::{self, Text, column, container, image, row, space, text, text_input},
};

pub type View<'a> = Element<'a, Ui>;
pub use crate::access::widgets::Press;

/// Reserve a small gutter so the thumb never hides a label or a hit target.
pub fn scrollable<'a>(content: impl Into<View<'a>>) -> widget::Scrollable<'a, Ui> {
    use widget::scrollable::{Direction, Scrollbar, Status};
    let bar = Scrollbar::new().width(9).scroller_width(5).spacing(4);
    widget::scrollable(content)
        .direction(Direction::Vertical(bar))
        .style(|theme, status| {
            let mut style = widget::scrollable::default(theme, status);
            let ink = colors(theme);
            let fill = match status {
                Status::Active {
                    is_vertical_scrollbar_disabled: true,
                    ..
                }
                | Status::Hovered {
                    is_vertical_scrollbar_disabled: true,
                    ..
                }
                | Status::Dragged {
                    is_vertical_scrollbar_disabled: true,
                    ..
                } => iced::Color::TRANSPARENT,
                Status::Dragged { .. } => ink.accent,
                Status::Hovered {
                    is_vertical_scrollbar_hovered: true,
                    ..
                } => ink.soft,
                _ if ink.canvas == iced::Color::BLACK => ink.text,
                Status::Hovered { .. } => ink.soft.scale_alpha(0.55),
                Status::Active { .. } => ink.soft.scale_alpha(0.28),
            };
            style.vertical_rail.background = None;
            style.vertical_rail.scroller.background = fill.into();
            style.vertical_rail.scroller.border = iced::border::rounded(3);
            style
        })
}

/// A short medium-weight label, respecting system shaping and fallback.
pub fn heading<'a>(label: impl text::IntoFragment<'a>, size: u32) -> Text<'a> {
    text(label)
        .font(Font {
            weight: font::Weight::Semibold,
            ..Font::DEFAULT
        })
        .size(size)
}

/// Quiet information shares the contrast-checked metadata color.
pub fn small<'a>(label: impl text::IntoFragment<'a>) -> Text<'a> {
    text(label).size(13).style(|theme| text::Style {
        color: Some(colors(theme).soft),
    })
}

/// Standard labeled button. Titles can borrow from the visible page.
pub fn labelled<'a>(label: impl text::IntoFragment<'a>, intent: Ui, kind: Kind) -> Press<'a> {
    button(text(label).size(14).center())
        .padding([7, 12])
        .style(styles::button(kind))
        .on_press(intent)
}

/// Single-choice state is encoded by text weight, check and background.
pub fn choice<'a>(label: impl text::IntoFragment<'a>, active: bool, intent: Ui) -> Press<'a> {
    let mut line = widget::Row::new().spacing(5).align_y(Center);
    if active {
        line = line.push(icon::check().size(13));
    }
    let kind = if active { Kind::Active } else { Kind::Outline };
    button(line.push(text(label).size(13)))
        .toggle(active)
        .padding([7, 10])
        .style(styles::button(kind))
        .on_press(intent)
}

/// Sidebar and menu items always include an adjacent text label.
pub fn action<'a>(
    glyph: Text<'a>,
    label: impl text::IntoFragment<'a>,
    intent: Ui,
    kind: Kind,
) -> Press<'a> {
    button(
        row![glyph.size(16), text(label).size(14)]
            .align_y(Center)
            .spacing(9),
    )
    .padding([8, 11])
    .style(styles::button(kind))
    .on_press(intent)
}

/// Tooltips expose compact actions in a dense header.
pub fn glyph<'a>(glyph: Text<'a>, label: &'static str, intent: Ui) -> View<'a> {
    contextual(glyph, label, "", intent)
}

/// Keep the visual tooltip short and announce the affected task when scanning controls by name.
pub fn contextual<'a>(
    glyph: Text<'a>,
    label: &'static str,
    context: &'a str,
    intent: Ui,
) -> View<'a> {
    let hit = button(container(glyph.size(17)).center(32))
        .padding(0)
        .name(label)
        .context(context)
        .style(styles::button(Kind::Muted))
        .on_press(intent);
    widget::tooltip(
        hit,
        container(text(label).size(13))
            .padding([6, 9])
            .style(styles::surface),
        widget::tooltip::Position::Bottom,
    )
    .gap(5)
    .into()
}

/// Form fields and quick capture share their focus ring.
pub fn input<'a>(hint: &'static str, value: &str, on: impl Fn(String) -> Ui + 'a) -> Input<'a> {
    named(hint, hint, value, on)
}

pub(crate) fn named<'a>(
    label: &'static str,
    hint: &str,
    value: &str,
    on: impl Fn(String) -> Ui + 'a,
) -> Input<'a> {
    Input::new(
        text_input(hint, value)
            .on_input(on)
            .padding([8, 10])
            .style(styles::input)
            .size(14),
        label,
    )
}

/// A visible, persistent label survives filled and password-masked fields.
pub fn field<'a>(
    label: &'static str,
    hint: &str,
    value: &str,
    on: impl Fn(String) -> Ui + 'a,
) -> View<'a> {
    column![small(label), named(label, hint, value, on)]
        .spacing(5)
        .into()
}

/// Full-width boolean preference with a visible status.
pub fn switch<'a>(label: impl text::IntoFragment<'a>, on: bool, intent: Ui) -> View<'a> {
    let mark = if on {
        icon::circle_check()
    } else {
        icon::circle()
    };
    button(
        row![
            mark.size(16),
            text(label).size(14).width(Fill),
            small(if on { "On" } else { "Off" })
        ]
        .align_y(Center)
        .spacing(9),
    )
    .toggle(on)
    .style(styles::button(if on { Kind::Active } else { Kind::Quiet }))
    .padding([7, 9])
    .width(Fill)
    .on_press(intent)
    .into()
}

/// Standard back action for a full panel or a compact sheet.
pub fn panel_title<'a>(label: impl text::IntoFragment<'a>) -> View<'a> {
    row![
        heading(label, 19),
        space::horizontal(),
        glyph(icon::x(), "Close  Esc", Ui::Back)
    ]
    .align_y(Center)
    .spacing(8)
    .into()
}

/// Embedded raster derived from the editable mark. No extra decoding per frame.
pub fn logo(app: &App, side: u32) -> View<'_> {
    match &app.mark {
        Some(handle) => image(handle.clone()).width(side).height(side).into(),
        None => container(icon::book_open().size(side)).center(side).into(),
    }
}
