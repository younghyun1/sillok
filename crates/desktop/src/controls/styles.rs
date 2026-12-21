//! Rendering primitives for lightweight controls and sheet surfaces.

use super::palette::colors;
use iced::{
    Border, Color, Theme,
    widget::{button as press, container, pick_list, text_editor, text_input},
};

/// Actions have a stable hit area even while the underlying model is busy.
#[derive(Copy, Clone)]
pub enum Kind {
    Primary,
    Quiet,
    Active,
    Muted,
    Danger,
    Outline,
}

/// Hover and press feedback is direct. No animation loop is needed.
pub fn button(kind: Kind) -> impl Fn(&Theme, press::Status) -> press::Style {
    move |theme, status| {
        let c = colors(theme);
        let hover = matches!(status, press::Status::Hovered | press::Status::Pressed);
        let pressed = status == press::Status::Pressed;
        let (ink, bg) = match kind {
            Kind::Primary => (
                c.on_accent,
                Some(c.accent.scale_alpha(if pressed {
                    0.74
                } else if hover {
                    0.90
                } else {
                    1.
                })),
            ),
            Kind::Active => (c.accent, Some(c.tint)),
            Kind::Danger => (c.danger, hover.then_some(c.danger.scale_alpha(0.12))),
            Kind::Quiet | Kind::Outline | Kind::Muted => {
                let ink = if hover {
                    c.accent
                } else if matches!(kind, Kind::Muted) {
                    c.soft
                } else {
                    c.text
                };
                (
                    ink,
                    hover.then_some(c.accent.scale_alpha(if pressed { 0.16 } else { 0.08 })),
                )
            }
        };
        let border = if matches!(kind, Kind::Outline) {
            border(c.line, 1., 8.)
        } else {
            border(Color::TRANSPARENT, 0., 8.)
        };
        let alpha = if status == press::Status::Disabled {
            0.45
        } else {
            1.
        };
        press::Style {
            text_color: ink.scale_alpha(alpha),
            background: bg.map(|v| v.scale_alpha(alpha).into()),
            border,
            ..Default::default()
        }
    }
}

/// An explicit two-unit focus ring is distinct from a tinted selection.
pub fn input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let c = colors(theme);
    let edge = match status {
        text_input::Status::Focused { .. } => border(c.accent, 2., 8.),
        text_input::Status::Hovered => border(c.soft, 1., 8.),
        _ => border(c.soft.scale_alpha(0.68), 1., 8.),
    };
    text_input::Style {
        background: c.paper.into(),
        border: edge,
        icon: c.soft,
        placeholder: c.soft,
        value: c.text,
        selection: c.accent.scale_alpha(0.2),
    }
}

/// Give section and page-size selectors the same surface and focus ring as text inputs.
pub fn picker(theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let c = colors(theme);
    let edge = match status {
        pick_list::Status::Active => border(c.soft.scale_alpha(0.68), 1., 8.),
        pick_list::Status::Hovered => border(c.soft, 1., 8.),
        pick_list::Status::Opened { .. } => border(c.accent, 2., 8.),
    };
    pick_list::Style {
        text_color: c.text,
        placeholder_color: c.soft,
        handle_color: c.soft,
        background: c.paper.into(),
        border: edge,
    }
}

/// Use the same focus ring and contrast as the adjacent single-line title.
pub fn body(theme: &Theme, status: text_editor::Status) -> text_editor::Style {
    let colors = colors(theme);
    let edge = match status {
        text_editor::Status::Focused { .. } => border(colors.accent, 2., 8.),
        text_editor::Status::Hovered => border(colors.soft, 1., 8.),
        _ => border(colors.soft.scale_alpha(0.68), 1., 8.),
    };
    text_editor::Style {
        background: colors.paper.into(),
        border: edge,
        placeholder: colors.soft,
        value: colors.text,
        selection: colors.accent.scale_alpha(0.2),
    }
}

/// Canvas sections are divided by whitespace and hairlines.
pub fn surface(theme: &Theme) -> container::Style {
    let c = colors(theme);
    panel(c.paper, c.line, 12.)
}

/// Recessed navigation stays separate from the date and content.
pub fn navigation(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(colors(theme).sidebar.into()),
        ..Default::default()
    }
}

/// Highlight a selected row without obscuring the action mark.
pub fn selection(theme: &Theme) -> container::Style {
    let c = colors(theme);
    container::Style {
        background: Some(c.tint.into()),
        border: border(c.accent, 1., 8.),
        ..Default::default()
    }
}

/// Small badges and confirmations.
pub fn panel(bg: Color, line: Color, radius: f32) -> container::Style {
    container::Style {
        background: Some(bg.into()),
        border: border(line, 1., radius),
        ..Default::default()
    }
}

/// Keep border geometry consistent across focused widgets.
pub fn border(color: Color, width: f32, radius: f32) -> Border {
    Border {
        color,
        width,
        radius: radius.into(),
    }
}
