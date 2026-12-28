//! Explicit enrollment, direct access and typed requests to an unlocked helper.

use super::{ctx::Ctx, dispatch as commands, secrets};
use crate::{
    cli::{
        args::{root::Command, vault::Operation},
        output::outcome::Outcome,
    },
    error::SillokError as Error,
    local::{
        api::{Reply, Request, unexpected},
        channel,
        startup::{self, Start},
        work,
    },
    vault::{inspection::Inspection, migration, profile::Vault},
};
use serde_json::json;
use sillok_wire::box_key::Cost;
use std::path::Path;

/// Route v1 commands without ever handing the v1 Git pipeline an encrypted profile.
pub fn existing(
    mut ctx: Ctx<'_>,
    command: Command,
    stdin: bool,
    direct: bool,
) -> Result<Outcome, Error> {
    if matches!(
        command,
        Command::Sync(_) | Command::Reset(_) | Command::Import(_) | Command::Migrate(_)
    ) {
        return Err(Error::operation(
            "vault_command",
            "Use vault backup and encrypted archive sync for this profile.",
        ));
    }
    if let Command::Export(args) = &command {
        if !args.plaintext || !direct {
            return Err(Error::operation(
                "plaintext_export",
                "A plaintext Work export requires --standalone --plaintext.",
            ));
        }
        ctx.warnings
            .push("Exporting private Work in plaintext.".into());
    }
    if let Command::Doctor(args) = command {
        if args.repair || args.prune {
            return Err(Error::operation(
                "vault_command",
                "Repair and pruning are unavailable on an enrolled store.",
            ));
        }
        return dispatch(ctx, Operation::Doctor, stdin, direct);
    }
    if !direct {
        if stdin {
            return Err(Error::Usage(
                "Use --password-stdin with --standalone or vault unlock.".into(),
            ));
        }
        return work::forward(ctx, command);
    }
    let mut vault = match open(&ctx.store_path, stdin) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    run(ctx, command, &mut vault)
}

/// Shorten the context lifetime to that of the explicitly unlocked owner.
fn run<'a>(mut ctx: Ctx<'a>, command: Command, vault: &'a mut Vault) -> Result<Outcome, Error> {
    ctx.vault = Some(vault);
    commands::route(ctx, command)
}

/// An offline command never persists credentials or starts a helper.
pub(super) fn open(path: &Path, stdin: bool) -> Result<Vault, Error> {
    let password = match secrets::password(stdin, "Vault password: ") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Vault::unlock(path, &password)
}

/// Enrollment and recovery operate exclusively under the profile ownership lock.
pub fn dispatch(
    ctx: Ctx<'_>,
    operation: Operation,
    stdin: bool,
    direct: bool,
) -> Result<Outcome, Error> {
    let path = &ctx.store_path;
    let data = match operation {
        Operation::RepairRelay { challenge, output } => {
            return super::repair::export(path, stdin, &challenge, &output);
        }
        Operation::ImportGit {
            repository,
            commit,
            directory,
            apply,
        } => {
            return super::repair::import(path, stdin, &repository, &commit, &directory, apply);
        }
        Operation::Inspect => {
            let value = match Inspection::read(path) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };

            match serde_json::to_value(value) {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            }
        }
        Operation::Create(_) | Operation::Upgrade(_) => {
            let upgrade = matches!(operation, Operation::Upgrade(_));
            let args = match operation {
                Operation::Create(args) | Operation::Upgrade(args) => args,
                _ => return Err(unexpected()),
            };
            match migration::preflight(path, upgrade) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match crate::vault::locations::separate(path, &args.kit_out, "kit_path") {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            let password = match secrets::new_password(stdin) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let cost = match Cost::DESKTOP.calibrate() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let kit = match secrets::create_kit(&args.kit_out) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let profile = match migration::enroll(path, &password, &kit, upgrade, cost) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let mut warnings = vec![
                "Move the verified recovery kit offline and keep it separate from the database."
                    .into(),
            ];
            if upgrade {
                warnings.push("The retained .legacy rollback copy and any previous Git history contain plaintext.".into());
            }
            return Ok(Outcome::read(
                "vault",
                json!({"profile":profile,"upgraded":upgrade,"locked":true}),
            )
            .with_warnings(warnings));
        }
        Operation::CancelUpgrade => {
            let password = match secrets::password(stdin, "Enrollment password: ") {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let retained = match migration::cancel(path, &password) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            json!({"retained":retained,"canceled":true})
        }
        Operation::Resume => {
            let password = match secrets::password(stdin, "Enrollment password: ") {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let profile = match migration::resume(path, &password) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            json!({"profile":profile,"locked":true})
        }
        Operation::Unlock { remember, keychain } => {
            let password = if keychain {
                String::new()
            } else {
                let mut secret = match secrets::password(stdin, "Vault password: ") {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                std::mem::take(&mut *secret)
            };
            match startup::launch(
                path,
                &Start {
                    password,
                    desktop: false,
                    use_keychain: keychain,
                    remember,
                },
            ) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            json!({"locked":false})
        }
        Operation::Lock => {
            let result = match channel::call(path, &Request::Lock) {
                Ok(value) => value,
                Err(error) if error.code() == "vault_locked" => {
                    match crate::vault::session::revoke_offline(path) {
                        Ok(()) => Reply::Locked,
                        Err(error) => return Err(error),
                    }
                }
                Err(error) => return Err(error),
            };
            if !matches!(result, Reply::Locked) {
                return Err(unexpected());
            }
            json!({"locked":true})
        }
        Operation::Recover { kit, kit_out } => {
            match crate::vault::locations::separate(path, &kit_out, "kit_path") {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            let old = match secrets::read_kit(&kit) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let password = match secrets::new_password(stdin) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let new = match secrets::create_kit(&kit_out) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let vault = match Vault::recover(path, &old, &password, &new) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            json!({"profile":vault.profile(),"recovered":true})
        }
        Operation::Passwd => {
            let old = match secrets::password(stdin, "Current password: ") {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let mut vault = match Vault::unlock(path, &old) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let next = match secrets::new_password(stdin) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match vault.change_password(&old, &next) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            json!({"changed":true})
        }
        Operation::Backup { destination, kit } => {
            return super::backup::export(path, stdin, &destination, kit.as_deref());
        }
        Operation::VerifyBackup { source, kit } => return super::backup::check(&source, &kit),
        Operation::RestoreBackup {
            source,
            kit,
            kit_out,
        } => return super::backup::restore(path, stdin, &source, &kit, &kit_out),
        Operation::Rollback {
            destination,
            plaintext: true,
        } => {
            let vault = match open(path, stdin) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match vault.restore_legacy(&destination) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            json!({"plaintext":true,"restored":true})
        }
        Operation::Rollback { .. } => {
            return Err(Error::Usage(
                "Confirm --plaintext to restore legacy data.".into(),
            ));
        }
        other => return super::application::request(ctx, other, stdin, direct),
    };
    Ok(Outcome::read("vault", data))
}
