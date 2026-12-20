//! Personal settings, reminder diagnostics and archive visibility.

use crate::{
    app::{
        catalog::CatalogEdit,
        edit::Field,
        events::{Panel, Setting as S, Ui},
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
    let mut body = column![
        panel_title("Settings"),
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
        labelled(
            format!("Text size · {}%", (prefs.scale() * 100.) as u16),
            Ui::Setting(S::Scale),
            Kind::Outline
        ),
        action(
            icon::map_pin(),
            "Open this view at launch",
            Ui::Setting(S::Pin),
            Kind::Outline
        ),
        rule::horizontal(1),
        heading("Reminders on this device", 17),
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
    for issue in &app.issues {
        body = body.push(small(issue.as_str()).color(app.ink().warning));
    }
    body.push(action(icon::bell(),"Send a private test alert",Ui::Setting(S::Test),Kind::Outline))
        .push(rule::horizontal(1)).push(heading("Privacy and access",17))
        .push(small("After unlock the local helper can sync, read the vault and handle private reminders while this window is closed."))
        .push(action(icon::users(),"Accounts and archives",Ui::Setting(S::Login),Kind::Outline))
        .push(labelled("Forget the device key",Ui::Setting(S::Forget),Kind::Danger))
        .push(action(icon::lock_keyhole(),"Lock vault",Ui::Panel(Panel::ConfirmLock),Kind::Primary))
        .push(rule::horizontal(1)).push(heading("Keyboard",17))
        .push(small("Ctrl or ⌘ with N adds a task, K searches all archives, F filters this view, Enter saves, and L locks. Type > in search for commands. Arrows select rows. Space checks in. Shift-click selects a range."))
        .push(small(format!("Sillok {} · {}",env!("CARGO_PKG_VERSION"),app.query.zone))).into()
}

/// Profiles may keep purely local archives even when a relay is configured.
pub fn connections(app: &App) -> View<'_> {
    let mut form=column![panel_title("Accounts and archives"),small("Together shows all accessible archives on this device. Each one keeps separate keys, membership and history.")].spacing(14);
    if let Some(state) = &app.session {
        form = form
            .push(small(format!("Account · {}", state.account)))
            .push(small(format!("Device · {}", state.device)));
        for archive in &state.archives {
            let label = format!(
                "{} · {} · {:?}{}",
                archive.name,
                archive.kind,
                archive.role,
                if archive.partial {
                    " · partial history"
                } else {
                    ""
                }
            );
            form = form.push(action(
                icon::archive(),
                label,
                Ui::Scope(Some(archive.scope.archive)),
                Kind::Quiet,
            ));
        }
    }
    form.push(rule::horizontal(1)).push(heading("Create an archive",17))
        .push(field("Name","Household",&app.organizer.archive_name,|v|Ui::Field(Field::ArchiveName,v)))
        .push(row![labelled("Private",Ui::Organize(CatalogEdit::CreateArchive(false)),Kind::Outline),
            labelled("Shared list",Ui::Organize(CatalogEdit::CreateArchive(true)),Kind::Primary)].spacing(8).wrap())
        .push(small("Creating a shared list does not invite anyone. Choose each member and history policy separately.")).into()
}
