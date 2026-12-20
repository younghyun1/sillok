//! Time labels use local civil time and the chosen clock, never a UTC day approximation.

use crate::app::model::App;
use jiff::Timestamp;
use sillok_core::task::Status;

/// Times align in compact lists.
pub fn clock(app: &App, at: Timestamp) -> String {
    let fmt = if app.preferences.clock12 {
        "%-I:%M %p"
    } else {
        "%H:%M"
    };
    app.zone.to_datetime(at).strftime(fmt).to_string()
}

/// Show each actor's actual timestamp in the viewing zone.
pub fn history(app: &App, at: Timestamp) -> String {
    format!(
        "{} · {}",
        app.zone.to_datetime(at).strftime("%d %b %Y"),
        clock(app, at)
    )
}

/// Human-readable status shared by filters and editors.
pub fn status(status: Status) -> &'static str {
    match status {
        Status::Open => "Open",
        Status::Active => "Active",
        Status::Blocked => "Blocked",
        Status::Completed => "Completed",
    }
}
