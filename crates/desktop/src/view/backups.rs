//! Portable recovery is deliberately separate from signing in or pairing.
use crate::{
    app::{
        events::Ui,
        gate::{Gate, GateInput as Input, Stage, Transfer},
    },
    controls::{parts::*, styles::Kind},
};
use iced::{
    Fill,
    widget::{column, row},
};

/// The profile's enrollment state determines whether a restore is available.
pub fn choices(stage: Stage) -> View<'static> {
    let (label, file) = match stage {
        Stage::Create => ("Restore a backup", Transfer::Restore),
        _ => ("Back up vault", Transfer::Backup),
    };
    row![
        labelled(
            label,
            Ui::Gate(Input::Visit(Stage::File(file))),
            Kind::Quiet
        ),
        labelled(
            "Verify backup",
            Ui::Gate(Input::Visit(Stage::File(Transfer::Drill))),
            Kind::Quiet
        )
    ]
    .spacing(8)
    .wrap()
    .into()
}

/// Describe the scope before requesting any secrets.
pub fn words(transfer: Transfer) -> (&'static str, &'static str, &'static str) {
    match transfer {
        Transfer::Backup => (
            "Back up your vault",
            "Save all archives and unsent changes in one encrypted file. Keep the offline recovery key separately. Anyone with both can restore this device.",
            "Save encrypted backup",
        ),
        Transfer::Drill => (
            "Verify a backup",
            "Check this file, its signed history and recovery key in temporary storage. Your profile stays untouched.",
            "Verify backup",
        ),
        Transfer::Restore => (
            "Restore a lost device",
            "This restores the original device identity. To add another device, create a vault and pair it instead. Sign in again for sync after restoring.",
            "Continue to new key",
        ),
    }
}

/// Keep the selected name visible. A system dialog owns path entry and permissions.
pub fn form<'a>(gate: &'a Gate, transfer: Transfer, submit: &'static str) -> View<'a> {
    let back = if gate
        .report
        .as_ref()
        .is_some_and(|info| info.version.is_none())
    {
        Stage::Create
    } else {
        Stage::Unlock
    };
    let label = match gate
        .file
        .as_deref()
        .and_then(|path| path.file_name())
        .and_then(|value| value.to_str())
    {
        Some(name) => name,
        None if transfer == Transfer::Backup => "Choose a new file…",
        None => "Choose a .sillok file…",
    };
    let mut fields = column![
        labelled(label, Ui::Gate(Input::Browse), Kind::Outline).width(Fill),
        small("Offline recovery key"),
        input("52 characters", &gate.old_kit, |s| Ui::Gate(
            Input::Recovery(s)
        ))
        .secure(true),
    ]
    .spacing(12);
    if transfer != Transfer::Drill {
        fields = fields
            .push(small(if transfer == Transfer::Backup {
                "Current vault password"
            } else {
                "New vault password · at least 15 characters"
            }))
            .push(
                input("Vault password", &gate.password, |s| {
                    Ui::Gate(Input::Password(s))
                })
                .secure(true)
                .id("password"),
            );
    }
    if transfer == Transfer::Restore {
        fields = fields
            .push(
                input("Repeat password", &gate.repeat, |s| {
                    Ui::Gate(Input::Repeat(s))
                })
                .secure(true),
            )
            .push(switch(
                "The original installation will stay offline",
                gate.reviewed,
                Ui::Gate(Input::Reviewed),
            ));
    }
    fields
        .push(labelled(submit, Ui::SubmitGate, Kind::Primary).width(Fill))
        .push(labelled("Back", Ui::Gate(Input::Visit(back)), Kind::Quiet))
        .into()
}
