//! Fixed contrast pairs and immutable themes. Category colors never become body text.

use crate::app::{model::App, preferences::Appearance};
use iced::{
    Color, Theme, color,
    theme::{Mode, Palette},
};
use std::sync::LazyLock;

/// One small role table for the four appearance settings.
#[derive(Copy, Clone)]
pub struct Ink {
    pub canvas: Color,
    pub paper: Color,
    pub sidebar: Color,
    pub line: Color,
    pub text: Color,
    pub soft: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub tint: Color,
    pub danger: Color,
    pub warning: Color,
}

pub const LIGHT: Ink = Ink {
    canvas: color!(0xF8F8F5),
    paper: Color::WHITE,
    sidebar: color!(0xEFF2EE),
    line: color!(0xD7DFD9),
    text: color!(0x202625),
    soft: color!(0x56635F),
    accent: color!(0x12665C),
    on_accent: Color::WHITE,
    tint: color!(0xDCEEE7),
    danger: color!(0xA73234),
    warning: color!(0x91521A),
};
pub const DARK: Ink = Ink {
    canvas: color!(0x151918),
    paper: color!(0x202624),
    sidebar: color!(0x1A201E),
    line: color!(0x39433F),
    text: color!(0xEDF2EF),
    soft: color!(0xB1BFBA),
    accent: color!(0x82DCC8),
    on_accent: color!(0x0B2822),
    tint: color!(0x1F3F37),
    danger: color!(0xFFA19E),
    warning: color!(0xFFD190),
};
pub const CONTRAST: Ink = Ink {
    canvas: Color::BLACK,
    paper: Color::BLACK,
    sidebar: Color::BLACK,
    line: Color::WHITE,
    text: Color::WHITE,
    soft: color!(0xF4F7F7),
    accent: color!(0x6FFFE6),
    on_accent: Color::BLACK,
    tint: color!(0x124A45),
    danger: color!(0xFFB6B5),
    warning: color!(0xFFF486),
};

/// Generate the extended widget palette only once.
fn make(name: &'static str, c: Ink) -> Theme {
    Theme::custom(
        name,
        Palette {
            background: c.canvas,
            text: c.text,
            primary: c.accent,
            success: c.accent,
            warning: c.warning,
            danger: c.danger,
        },
    )
}
static DAY: LazyLock<Theme> = LazyLock::new(|| make("Day", LIGHT));
static NIGHT: LazyLock<Theme> = LazyLock::new(|| make("Night", DARK));
static HIGH: LazyLock<Theme> = LazyLock::new(|| make("Contrast", CONTRAST));

impl App {
    /// Follow the live system appearance unless the user chose a fixed palette.
    pub fn theme(&self) -> Theme {
        match self.preferences.appearance {
            Appearance::Contrast => HIGH.clone(),
            Appearance::Dark => NIGHT.clone(),
            Appearance::System if self.mode == Mode::Dark => NIGHT.clone(),
            _ => DAY.clone(),
        }
    }

    /// Resolve colors for an illustration outside the widget theme callbacks.
    pub fn ink(&self) -> Ink {
        colors(&self.theme())
    }
}

/// Map native widget states to the current immutable token set.
pub fn colors(theme: &Theme) -> Ink {
    let bg = theme.palette().background;
    if bg == Color::BLACK {
        CONTRAST
    } else if bg == DARK.canvas {
        DARK
    } else {
        LIGHT
    }
}

/// Only decorative glyphs use user-provided RGB.
pub fn decoration(rgb: u32) -> Color {
    Color::from_rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}
