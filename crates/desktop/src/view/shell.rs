//! Responsive shell. The inspector replaces the timeline, and the timeline folds into a sheet.

use super::{agenda, details, gate, insights, library, organizer, preferences, timeline, tools};
use crate::{
    app::{
        events::{Panel, Ui},
        model::App,
    },
    controls::{
        parts::*,
        styles::{self, Kind},
    },
    icon,
};
use iced::{
    Center, Fill,
    widget::{Column, Row, column, container, row, text},
};
use sillok_core::client::Pane;
use sillok_forms::edit::Creation;

const SIDEBAR: u16 = 192;
const INSPECTOR: u16 = 378;

/// Select only the current screen. Locked views hold no dormant task widgets.
pub fn view(app: &App) -> View<'_> {
    if app.session.is_none() {
        return gate::screen(app);
    }
    if let Some(picker) = app.calendar {
        return sheet(app, super::dates::month(app, picker), 436);
    }
    let mut main = Column::new().width(Fill).height(Fill);
    if let Some(error) = app.error.as_deref() {
        main = main.push(feedback(app, error, true));
    } else if app.panel == Panel::Main
        && let Some(travel) = app.page.as_ref().and_then(|p| p.travel.as_ref())
    {
        main = main.push(journey(app, travel));
    }
    main = main.push(match app.panel {
        Panel::Menu => library::sidebar(app),
        Panel::Timeline => timeline::view(app),
        Panel::Finished => sheet(app, super::finished::view(app), 620),
        Panel::Reminders => sheet(app, super::reviews::reminders(app), 640),
        Panel::Review => sheet(app, super::reviews::view(app), 640),
        Panel::Snooze => sheet(app, super::snooze::view(app), 500),
        Panel::Settings => sheet(app, preferences::settings(app), 620),
        Panel::Share => sheet(app, super::share::view(app), 620),
        Panel::Organize => sheet(app, organizer::view(app), 740),
        Panel::Bulk => sheet(app, tools::bulk(app), 600),
        Panel::Export | Panel::ConfirmDelete | Panel::ConfirmLock => {
            sheet(app, tools::confirm(app), 480)
        }
        Panel::Editor if app.size.width < 900. => details::view(app),
        _ => workspace(app),
    });
    // Leave the toolbar and current pointer target in place while the Undo timer runs.
    if app.error.is_none()
        && let Some(label) = app.banner
    {
        main = main.push(feedback(app, label, false));
    }
    if app.size.width < 1080. || app.panel == Panel::Menu {
        return main.into();
    }
    let side = container(library::sidebar(app)).width(f32::from(SIDEBAR));
    if app.preferences.rtl {
        row![main, side].into()
    } else {
        row![side, main].into()
    }
}

/// Short forms remain vertically accessible on small displays and at high text zoom.
fn sheet<'a>(app: &App, contents: View<'a>, max: u32) -> View<'a> {
    let pad = if app.size.width < 500. { 12 } else { 28 };
    let panel = container(contents).padding(pad).max_width(max).width(Fill);
    scrollable(container(panel).center_x(Fill))
        .height(Fill)
        .into()
}

/// Transient feedback is in the normal layout and never covers the focused row.
fn feedback<'a>(app: &App, label: &'a str, error: bool) -> View<'a> {
    let mut line = row![text(label).size(14).width(Fill)]
        .spacing(12)
        .align_y(Center);
    if error {
        line = line.push(labelled("Retry", Ui::Retry, Kind::Outline));
    } else if app.undo.is_some() {
        line = line.push(action(icon::undo_2(), "Undo", Ui::Undo, Kind::Quiet));
    }
    line = line.push(glyph(icon::x(), "Dismiss", Ui::CloseMessage));
    let c = app.ink();
    container(line)
        .padding([5, 16])
        .width(Fill)
        .style(move |_| styles::panel(c.paper, if error { c.danger } else { c.accent }, 0.))
        .into()
}

/// The central list always gets the remaining flexible width.
fn workspace(app: &App) -> View<'_> {
    let pad = if app.size.width < 600. { 12 } else { 24 };
    let insights = app.query.pane == Pane::Insights;
    let middle = if insights {
        let nav = if app.size.width >= 1080. { SIDEBAR } else { 0 };
        let editor = if app.panel == Panel::Editor {
            INSPECTOR
        } else {
            0
        };
        insights::view(app, app.size.width - f32::from(nav + editor + pad * 2))
    } else {
        agenda::view(app)
    };
    let body = container(column![toolbar(app), middle].spacing(16))
        .padding(pad)
        .height(Fill)
        .width(Fill);
    let side = match app.panel {
        Panel::Editor => Some(container(details::view(app)).width(f32::from(INSPECTOR))),
        _ if app.size.width >= 820. && !insights && app.query.pane != Pane::Journal => {
            Some(container(timeline::view(app)).width((app.size.width * 0.24).clamp(264., 360.)))
        }
        _ => None,
    };
    match side {
        Some(sheet) if app.preferences.rtl => row![sheet, body].into(),
        Some(sheet) => row![body, sheet].into(),
        None => body.into(),
    }
}

/// Capture and search are reachable from both the keyboard and compact navigation.
fn toolbar(app: &App) -> View<'_> {
    let mut head = Row::new().align_y(Center).spacing(8).width(Fill);
    if app.size.width < 1080. {
        head = head.push(glyph(icon::menu(), "Navigation", Ui::Panel(Panel::Menu)));
    }
    let narrow = app.size.width < 600.;
    if app.search.is_some() {
        use sillok_core::client::SearchArea::{History, Notes, Summary};
        let head = head
            .push(
                input(
                    if app.query.pane == Pane::Search {
                        "Search all archives or type >"
                    } else {
                        "Filter this view"
                    },
                    &app.query.text,
                    Ui::Search,
                )
                .id("search")
                .on_submit(Ui::OpenFocused),
            )
            .push(glyph(icon::x(), "End search", Ui::Clear));
        if app.query.text.starts_with('>') {
            return head.into();
        }
        let mut choices = row![small(if app.query.pane == Pane::Search {
            "All archives"
        } else {
            "In this view"
        })]
        .spacing(5)
        .align_y(Center);
        for (label, area) in [
            ("Titles, tags, categories", Summary),
            ("+ Body", Notes),
            ("+ History", History),
        ] {
            choices = choices.push(choice(label, app.query.area == area, Ui::Area(area)));
        }
        return column![head, choices.wrap().vertical_spacing(4)]
            .spacing(6)
            .into();
    }
    let title = if app.query.pane == Pane::Today && app.query.date != app.today() {
        "Day"
    } else {
        library::current(app)
    };
    let mut label = column![heading(title, 24)].spacing(2);
    if !narrow {
        label = label.push(small(app.query.date.strftime("%A, %B %-d").to_string()));
    }
    head = head.push(label.width(Fill));
    if app.draft_available && app.panel != Panel::Editor {
        head = head.push(glyph(icon::notebook_pen(), "Resume draft", Ui::EditAgain));
    }
    if app.query.archive.is_some() && !narrow {
        head = head.push(labelled(
            library::archive(app, app.target()),
            Ui::Panel(Panel::Menu),
            Kind::Active,
        ));
    }
    if app.size.width < 820. && !matches!(app.query.pane, Pane::Insights | Pane::Journal) {
        head = head.push(glyph(
            icon::clock_3(),
            "Timeline",
            Ui::Panel(Panel::Timeline),
        ));
    }
    head = head.push(glyph(
        icon::search(),
        "Search  Ctrl / ⌘ K",
        Ui::ToggleSearch(true),
    ));
    if narrow {
        head.push(glyph(icon::plus(), "Add", Ui::New(Creation::Task)))
            .into()
    } else {
        head.push(action(
            icon::plus(),
            "Add",
            Ui::New(Creation::Task),
            Kind::Primary,
        ))
        .into()
    }
}

/// Show the before and after instants in the same device zone.
fn journey<'a>(app: &App, travel: &'a sillok_core::client::Travel) -> View<'a> {
    let label = |ms| match jiff::Timestamp::from_millisecond(ms) {
        Ok(at) => crate::controls::time::history(app, at),
        Err(_) => String::new(),
    };
    let before = match travel.previous_ms {
        Some(at) => label(at),
        None => String::new(),
    };
    let after = label(travel.request.next_ms);
    let message = column![
        text(format!(
            "Move {} from {} to {}?",
            travel.title, travel.previous, travel.request.zone
        ))
        .size(15),
        small(format!("Next in local time   {before}   →   {after}"))
    ]
    .spacing(3);
    let actions = row![
        labelled("Keep zone", Ui::Travel(false), Kind::Quiet),
        labelled("Move future times", Ui::Travel(true), Kind::Primary)
    ]
    .spacing(8);
    let body: View<'a> = if app.size.width < 850. {
        column![message, actions].spacing(6).into()
    } else {
        row![message.width(Fill), actions].align_y(Center).into()
    };
    let ink = app.ink();
    container(body)
        .width(Fill)
        .padding([10, 16])
        .style(move |_| styles::panel(ink.paper, ink.accent, 0.))
        .into()
}
