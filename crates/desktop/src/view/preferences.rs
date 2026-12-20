//! Personal settings, reminder diagnostics and archive visibility.

use crate::{
    app::{
        events::{Panel, Setting as S, Ui, Zoom},
        model::App,
        preferences::Appearance as A,
    },
    controls::{parts::*, styles::Kind, time},
    icon,
};
use iced::widget::{column, row, rule};
use jiff::Timestamp;

/// No reminder test or plaintext export is run on opening this screen.
pub fn settings(app: &App) -> View<'_> {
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
    let mut body = column![
        panel_title("Settings"),
        labelled(
            "Review conflicting changes",
            Ui::Panel(Panel::Review),
            Kind::Outline
        ),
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
        rule::horizontal(1),
        heading("Reminders on this device", 17),
        startup(app),
        switch("Mute all reminders here", app.muted, Ui::Setting(S::Mute))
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
    body = body.push(small(app.cache.summary()));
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
    body=body.push(action(icon::bell(),"Send a private test alert",Ui::Setting(S::Test),Kind::Outline))
        .push(rule::horizontal(1)).push(heading("Privacy and access",17))
        .push(small("After unlock the local helper can sync, read the vault and handle private reminders while this window is closed."))
        .push(action(icon::users(),"Accounts and archives",Ui::Setting(S::Login),Kind::Outline))
        .push(labelled("Forget the device key",Ui::Setting(S::Forget),Kind::Danger))
        .push(small("Lock first to make or check an encrypted backup. Restoring a lost device requires an empty profile and the original recovery key."))
        .push(action(icon::lock_keyhole(),"Lock vault",Ui::Panel(Panel::ConfirmLock),Kind::Primary))
        .push(rule::horizontal(1)).push(heading("Encryption and sync policy",17));
    for layer in &app.security {
        body = body.push(small(layer.as_str()));
    }
    body.push(rule::horizontal(1)).push(heading("Keyboard",17))
        .push(small("Ctrl or ⌘ with N adds a task, K searches all archives, F filters this view, Enter saves, and L locks. Type > in search for commands. Arrows select rows. Space checks in. Shift-click selects a range."))
        .push(small(format!("Sillok {} · {}",env!("CARGO_PKG_VERSION"),app.query.zone))).into()
}

/// Registration opens the unlock prompt. No persisted vault material is passed to the OS.
pub fn startup(app: &App) -> View<'_> {
    use crate::login::startup::Startup::*;
    let change = Ui::Setting(S::Startup);
    match app.startup {
        Enabled | Disabled => column![
            switch("Open Sillok at sign-in", app.startup == Enabled, change),
            small("Unlock once after sign-in to start reminders and sync.")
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
