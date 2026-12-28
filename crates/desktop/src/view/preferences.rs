//! Personal settings, reminder diagnostics and archive visibility.

use crate::{
    app::{
        events::{Panel, Setting as S, Ui, Zoom},
        model::App,
        preferences::{Appearance as A, Section},
    },
    controls::{
        parts::*,
        styles::{self, Kind},
        time,
    },
    icon,
};
use iced::{
    Fill,
    widget::{column, container, pick_list, row, rule},
};
use jiff::Timestamp;

/// Only the details pane scrolls. The section controls and Close stay in reach.
pub fn settings(app: &App) -> View<'_> {
    let section = match app.panel {
        Panel::Share => Section::Account,
        _ => app.settings_section,
    };
    let body = match section {
        Section::Appearance => appearance(app),
        Section::Reminders => reminders(app),
        Section::Privacy => privacy(app),
        Section::Diagnostics => diagnostics(app),
        Section::Keyboard => keyboard(app),
        Section::Account => super::share::view(app),
    };
    let detail = container(
        scrollable(container(body).width(Fill).padding(16))
            .id("settings-body")
            .height(Fill),
    )
    .style(styles::surface)
    .width(Fill);
    let select = |section| Ui::Setting(S::Section(section));
    let mut panel = column![panel_title("Settings")].spacing(14);
    let modal = app.panel == Panel::Share && app.share.confirm.is_some();
    if modal {
        panel = panel.push(detail);
    } else if app.size.width < 740. {
        let picker = pick_list(Section::ALL, Some(section), select)
            .style(styles::picker)
            .width(Fill)
            .padding(10)
            .text_size(15);
        panel = panel.push(picker).push(detail);
    } else {
        let mut nav = column![].spacing(4);
        for entry in Section::ALL {
            let symbol = match entry {
                Section::Appearance => icon::sliders_horizontal(),
                Section::Reminders => icon::bell(),
                Section::Account => icon::users(),
                Section::Privacy => icon::lock_keyhole(),
                Section::Diagnostics => icon::list_checks(),
                Section::Keyboard => icon::command(),
            };
            let active = entry == section;
            let style = if active { Kind::Active } else { Kind::Quiet };
            nav = nav.push(
                action(symbol, entry.label(), select(entry), style)
                    .toggle(active)
                    .width(Fill),
            );
        }
        let nav = scrollable(nav.width(182)).height(Fill);
        let columns = if app.preferences.rtl {
            row![detail, nav]
        } else {
            row![nav, detail]
        };
        panel = panel.push(columns.spacing(18).height(Fill));
    }
    let pad = if app.size.width < 550. { 12 } else { 24 };
    container(panel.width(Fill).height(Fill).padding(pad).max_width(910))
        .center_x(Fill)
        .into()
}

/// Display choices are local to the current encrypted vault.
fn appearance(app: &App) -> View<'_> {
    let prefs = &app.preferences;
    let mut modes = row![].spacing(6);
    for (mode, label) in [
        (A::System, "System"),
        (A::Light, "Light"),
        (A::Dark, "Dark"),
        (A::Contrast, "High contrast"),
    ] {
        modes = modes.push(choice(label, prefs.appearance == mode, Ui::Theme(mode)));
    }
    let mut sizes = row![].spacing(6);
    for (level, label) in [(0, "100%"), (1, "125%"), (2, "150%"), (3, "200%")] {
        sizes = sizes.push(choice(
            label,
            prefs.large == level,
            Ui::Setting(S::Scale(Zoom::Level(level))),
        ));
    }
    column![
        heading("Appearance", 17),
        modes.wrap().vertical_spacing(5),
        switch("Compact rows", prefs.compact, Ui::Setting(S::Compact)),
        switch("Reduce motion", prefs.reduce_motion, Ui::Setting(S::Motion)),
        switch("12-hour clock", prefs.clock12, Ui::Setting(S::Clock)),
        switch(
            "Start weeks on Sunday",
            prefs.sunday,
            Ui::Setting(S::Sunday)
        ),
        switch("Right-to-left panels", prefs.rtl, Ui::Setting(S::Rtl)),
        small("Text size"),
        sizes.wrap().vertical_spacing(5),
        action(
            icon::map_pin(),
            "Open this view at launch",
            Ui::Setting(S::Pin),
            Kind::Outline
        ),
    ]
    .spacing(10)
    .into()
}

/// Keep the next actual reminder beside its local controls.
fn reminders(app: &App) -> View<'_> {
    let mut body = column![
        heading("Reminders on this device", 17),
        startup(app),
        switch("Mute all reminders here", app.muted, Ui::Setting(S::Mute)),
        action(
            icon::bell(),
            "Send a private test alert",
            Ui::Setting(S::Test),
            Kind::Outline
        ),
    ]
    .spacing(10);
    let wake = app.session.as_ref().and_then(|s| s.wake);
    if let Some(ms) = wake
        && let Ok(at) = Timestamp::from_millisecond(ms)
    {
        body = body.push(small(format!(
            "Next helper deadline · {}",
            time::history(app, at)
        )));
    }
    body.into()
}

/// Diagnostic logs are retrieved on request.
fn diagnostics(app: &App) -> View<'_> {
    let mut body = column![
        heading("Diagnostics", 17),
        small(app.cache.summary()),
        labelled(
            "Review conflicting changes",
            Ui::Panel(Panel::Review),
            Kind::Outline
        )
    ]
    .spacing(10);
    for issue in &app.issues {
        body = body.push(small(issue.as_str()).color(app.ink().warning));
    }
    let label = if app.log.is_empty() {
        "Show helper diagnostics"
    } else {
        "Refresh helper diagnostics"
    };
    body = body.push(labelled(label, Ui::Setting(S::Log), Kind::Outline));
    for entry in &app.log {
        body = body.push(small(entry.as_str()));
    }
    if !app.issues.is_empty() || !app.log.is_empty() {
        body = body.push(labelled(
            "Clear diagnostics",
            Ui::Setting(S::ClearDiagnostics),
            Kind::Muted,
        ));
    }
    body.into()
}

/// Keep access decisions and the effective sync policy in the same panel.
fn privacy(app: &App) -> View<'_> {
    let mut body = column![
        heading("Privacy and access",17),
        small("After unlock the local helper can sync, read the vault and handle private reminders while this window is closed."),
        action(icon::lock_keyhole(),"Lock vault",Ui::Panel(Panel::ConfirmLock),Kind::Primary),
        labelled("Forget the device key",Ui::Setting(S::Forget),Kind::Danger),
        small("Lock first to make or check an encrypted backup. Restoring a lost device requires an empty profile and the original recovery key."),
        rule::horizontal(1),
        heading("Encryption and sync policy",17)
    ].spacing(10);
    for layer in &app.security {
        body = body.push(small(layer.as_str()));
    }
    body.into()
}

/// Match the bindings dispatched by the workspace.
fn keyboard(app: &App) -> View<'_> {
    column![
        heading("Keyboard",17),
        small("Ctrl or ⌘ with N adds a task, K searches all archives, F filters this view, Enter saves, and L locks."),
        small("Type > in search for commands. Up and Down select tasks. Right opens a branch or enters it. Left collapses a branch or moves to its parent."),
        small("Space checks in. Shift-click selects a range."),
        rule::horizontal(1),
        small(format!("Sillok {} · {}",env!("CARGO_PKG_VERSION"),app.query.zone))
    ].spacing(10).into()
}

/// Registration opens the unlock prompt. No persisted vault material is passed to the OS.
pub fn startup(app: &App) -> View<'_> {
    use crate::login::startup::Startup::*;
    let change = Ui::Setting(S::Startup);
    match app.startup {
        Enabled | Disabled => column![
            switch("Open Sillok at sign-in", app.startup == Enabled, change),
            small("Saved unlocks resume reminders and sync for the rest of the 24 hours.")
        ]
        .spacing(4)
        .into(),
        Pending => small("Checking sign-in settings…").into(),
        CustomProfile => small("Sign-in startup is available in the default profile.").into(),
        External | Unavailable => {
            let note = if app.startup == External {
                "Startup is managed by your system. Check Login Items or Startup Apps."
            } else {
                "Login registration is unavailable. Check your installation and permissions."
            };
            column![small(note), labelled("Check again", change, Kind::Outline)]
                .spacing(4)
                .into()
        }
    }
}
