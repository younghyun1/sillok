//! Enrollment presents the real local source and an obligatory offline recovery step.

use crate::{
    app::{
        events::Ui,
        gate::{GateInput as Input, Saved, Stage},
        model::App,
    },
    controls::{
        parts::*,
        styles::{self, Kind},
    },
    icon,
};
use iced::{
    Background, Center, Color, Fill, Font, Length, color, gradient,
    widget::{Column, canvas, column, container, row, space, stack, text},
};

/// At narrow widths the hero folds into a small header above the form.
pub fn screen(app: &App) -> View<'_> {
    let wide = app.size.width >= 850.;
    let mut fields = Column::new().spacing(16).width(Fill);
    if !wide {
        fields = fields.push(
            row![logo(app, 44), heading("Sillok", 24)]
                .spacing(10)
                .align_y(Center),
        );
    }
    let gate = &app.gate;
    let (title, description, submit) = match gate.stage {
        Stage::File(transfer) => super::backups::words(transfer),
        Stage::Inspect => (
            "Opening Sillok",
            "Checking this profile on your device.",
            "",
        ),
        Stage::Unlock => (
            "Welcome back",
            match gate.saved {
                Saved::PasswordRequired => {
                    "Your saved unlock has expired or predates this update. Enter your local vault password once to start a new session."
                }
                Saved::Retry => {
                    "Enter your vault password or unlock your OS credential store and retry."
                }
                Saved::None => "Unlock your local vault to see Today.",
            },
            "Unlock vault",
        ),
        Stage::Create => (
            "Create your vault",
            "Your tasks and reminders live on this device. Choose a password of at least 15 characters.",
            "Continue",
        ),
        Stage::Upgrade => (
            "Bring your history",
            "Your current archive will become Work. Personal starts empty. Choose a new vault password of at least 15 characters.",
            "Review recovery key",
        ),
        Stage::Resume => (
            "Resume migration",
            "Use the password you chose when you started the migration.",
            "Resume migration",
        ),
        Stage::Recover => (
            "Recover this vault",
            "Recovery replaces the database key and signs this device out locally. Sign in again to end its old server sessions. Keep the old key for earlier backups.",
            "Replace recovery key",
        ),
        Stage::Kit => (
            "Save your recovery key",
            "Write this key down and keep it offline. It can unlock your vault without your password. This is the only time it will be shown.",
            "I saved the key",
        ),
    };
    fields = fields.push(column![heading(title, 27), small(description)].spacing(8));
    if matches!(gate.stage, Stage::Create | Stage::Upgrade | Stage::Recover) {
        fields=fields.push(small("Development build. Use test data until encryption and recovery have had independent review.").color(app.ink().warning));
    }
    if let Some(message) = gate.notice {
        fields = fields.push(small(message).color(app.ink().accent));
    }
    if let Some(error) = &app.error {
        fields = fields.push(text(error.as_str()).size(14).color(app.ink().danger));
    }
    if app.busy {
        fields = fields.push(small(if matches!(gate.stage, Stage::File(_)) {
            "Verifying encrypted backup…"
        } else {
            "Unlocking locally…"
        }));
    } else if let Stage::File(transfer) = gate.stage {
        fields = fields.push(super::backups::form(gate, transfer, submit));
    } else if gate.stage == Stage::Inspect {
        if app.error.is_some() {
            fields = fields.push(labelled("Retry", Ui::Retry, Kind::Outline));
        }
    } else if gate.stage == Stage::Kit {
        if let Some(kit) = &gate.kit {
            let mut lines = Column::new().spacing(4);
            for part in kit.as_bytes().chunks(20) {
                if let Ok(raw) = std::str::from_utf8(part) {
                    lines = lines.push(text(raw).font(Font::MONOSPACE).size(17));
                }
            }
            fields = fields
                .push(
                    container(lines)
                        .width(Fill)
                        .padding(16)
                        .style(styles::surface),
                )
                .push(
                    column![
                        small("Final eight characters"),
                        input("XXXXXXXX", &gate.proof, |s| Ui::Gate(Input::Proof(s)))
                            .id("proof")
                            .on_submit(Ui::SubmitGate)
                    ]
                    .spacing(6),
                )
                .push(labelled(submit, Ui::SubmitGate, Kind::Primary).width(Fill))
                .push(labelled("Back", Ui::Gate(Input::Back), Kind::Quiet));
        }
    } else {
        if gate.stage == Stage::Upgrade {
            fields = fields.push(migration(app));
        }
        if gate.stage == Stage::Recover {
            fields = fields.push(
                column![
                    small("Current recovery key"),
                    input("Offline key", &gate.old_kit, |s| Ui::Gate(Input::Recovery(
                        s
                    )))
                    .secure(true)
                ]
                .spacing(6),
            );
        }
        let fresh = matches!(gate.stage, Stage::Create | Stage::Upgrade | Stage::Recover);
        let password = input("Vault password", &gate.password, |s| {
            Ui::Gate(Input::Password(s))
        })
        .secure(true)
        .id("password");
        fields = fields.push(
            column![
                small(if fresh { "New password" } else { "Password" }),
                password.on_submit(Ui::SubmitGate)
            ]
            .spacing(6),
        );
        if fresh {
            fields = fields.push(
                column![
                    small("Confirm password"),
                    input("Repeat password", &gate.repeat, |s| Ui::Gate(
                        Input::Repeat(s)
                    ))
                    .secure(true)
                    .on_submit(Ui::SubmitGate)
                ]
                .spacing(6),
            );
        }
        fields = fields
            .push(switch(
                "Stay unlocked for 24 hours on this device",
                !gate.password_only,
                Ui::Gate(Input::Remember),
            ))
            .push(labelled(submit, Ui::SubmitGate, Kind::Primary).width(Fill));
        if gate.stage == Stage::Unlock {
            if gate.saved == Saved::Retry {
                fields = fields.push(
                    action(
                        icon::key_round(),
                        "Retry saved unlock",
                        Ui::Keychain,
                        Kind::Outline,
                    )
                    .width(Fill),
                );
            }
            fields = fields.push(labelled(
                "Use a recovery key",
                Ui::Gate(Input::ToggleRecovery),
                Kind::Quiet,
            ));
        } else if gate.stage == Stage::Recover {
            fields = fields.push(labelled(
                "Back to unlock",
                Ui::Gate(Input::ToggleRecovery),
                Kind::Quiet,
            ));
        }
        if matches!(gate.stage, Stage::Create | Stage::Unlock) {
            fields = fields.push(super::backups::choices(gate.stage));
        }
        fields = fields.push(
            row![
                icon::lock_keyhole().size(14).color(app.ink().soft),
                small(if !gate.password_only {
                    "Anyone using this OS account can reopen Sillok for 24 hours, including after restart. Lock Vault ends access early."
                } else {
                    "The helper stays open until you lock, sign out or reach 24 hours. No unlock is saved for restart."
                })
            ]
            .spacing(8),
        );
    }
    let inner = container(fields)
        .max_width(456)
        .padding(if app.size.width < 480. { 16 } else { 32 });
    let form = scrollable(
        container(inner)
            .center_x(Fill)
            .height(Length::Shrink)
            .padding([36, 0]),
    )
    .height(Length::Shrink);
    let form = container(form).center(Fill);
    if wide {
        row![hero(app), form].into()
    } else {
        form.into()
    }
}

/// Always mention the plaintext rollback copy, including the WAL and remote history.
fn migration(app: &App) -> View<'_> {
    let gate = &app.gate;
    let mut summary = Column::new().spacing(8);
    if let Some(report) = &gate.report {
        if let (Some(records), Some(events)) = (report.records, report.events) {
            summary = summary.push(heading(
                format!("{records} records  ·  {events} events"),
                15,
            ));
        }
        summary = summary.push(small(format!(
            "Allow at least {} MiB of local space.",
            report.estimated_bytes.div_ceil(1 << 20)
        )));
        if let Some(available) = report.available_bytes {
            summary = summary.push(small(format!(
                "{} MiB available on this volume.",
                available >> 20
            )));
        }
        if report.has_wal {
            summary = summary.push(small("Pending database journal entries will be included."));
        }
        if report.has_legacy_remote {
            summary = summary.push(small(
                "Existing Git history stays unchanged and can contain plaintext.",
            ));
        }
    }
    summary=summary.push(small("The original plaintext database will remain beside the encrypted copy for rollback. Protect both until you verify the migration."))
        .push(switch("Keep my rollback copy",gate.reviewed,Ui::Gate(Input::Reviewed)));
    container(summary).padding(14).style(styles::surface).into()
}

/// Glass layers stay confined to the launch illustration.
fn hero(app: &App) -> View<'_> {
    let backdrop = container(canvas(super::art::Water).width(Fill).height(Fill)).style(|_| {
        let sky = gradient::Linear::new(iced::Radians(2.90))
            .add_stop(0., color!(0x0878A3))
            .add_stop(0.52, color!(0x008C98))
            .add_stop(1., color!(0xB2EFCE));
        container::Style {
            background: Some(Background::Gradient(sky.into())),
            ..Default::default()
        }
    });
    let brand = column![
        logo(app, 128),
        heading("Sillok", 40).color(Color::WHITE),
        space::vertical().height(32)
    ]
    .align_x(Center)
    .spacing(14);
    container(stack![backdrop, container(brand).center(Fill)])
        .width(Length::FillPortion(1))
        .height(Fill)
        .into()
}
