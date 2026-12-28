//! Explicit enrollment, recovery and unlock. No secret goes into navigation history or a log.

use sillok::vault::inspection::Inspection;
use sillok_wire::local::Kit;
use zeroize::Zeroizing;

/// The gate never infers migration consent from a missing password.
#[derive(Copy, Clone, PartialEq, Eq, Default)]
pub enum Stage {
    #[default]
    Inspect,
    Create,
    Upgrade,
    Resume,
    Unlock,
    Recover,
    File(Transfer),
    Kit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    Backup,
    Drill,
    Restore,
}

#[derive(Clone)]
pub enum GateInput {
    Password(String),
    Repeat(String),
    Recovery(String),
    Proof(String),
    Remember,
    ToggleRecovery,
    Back,
    Visit(Stage),
    Browse,
    Chosen(Option<std::path::PathBuf>),
    Reviewed,
}

/// A local hint for the unlock form. The helper authenticates the grant independently.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Saved {
    #[default]
    None,
    PasswordRequired,
    Retry,
}

impl Saved {
    /// Inspect on the blocking worker, never in a render pass.
    pub fn inspect(path: &std::path::Path) -> Self {
        if sillok::vault::session::resumable(path) {
            Self::Retry
        } else if sillok::storage::path::with_suffix(path, ".trusted").exists() {
            Self::PasswordRequired
        } else {
            Self::None
        }
    }
}

#[derive(Default)]
pub struct Gate {
    pub stage: Stage,
    pub file: Option<std::path::PathBuf>,
    pub notice: Option<&'static str>,
    pub source: Stage,
    pub report: Option<Inspection>,
    pub password: Zeroizing<String>,
    pub repeat: Zeroizing<String>,
    pub old_kit: Zeroizing<String>,
    pub proof: Zeroizing<String>,
    pub kit: Option<Zeroizing<String>>,
    pub password_only: bool,
    pub saved: Saved,
    pub reviewed: bool,
}

impl Gate {
    /// Derive the initial screen from read-only local inspection.
    pub fn found(&mut self, report: Inspection, saved: Saved) {
        let stage = match report.version {
            _ if report.interrupted => Stage::Resume,
            Some(4) => Stage::Unlock,
            Some(_) => Stage::Upgrade,
            None => Stage::Create,
        };
        *self = Self {
            stage,
            source: stage,
            report: Some(report),
            saved,
            password_only: self.password_only,
            ..Self::default()
        };
    }

    /// Accept typing without submitting, even on an incomplete passphrase.
    pub fn input(&mut self, input: GateInput) {
        match input {
            GateInput::Password(s) => self.password = Zeroizing::new(s),
            GateInput::Repeat(s) => self.repeat = Zeroizing::new(s),
            GateInput::Recovery(s) => self.old_kit = Zeroizing::new(s),
            GateInput::Proof(s) => self.proof = Zeroizing::new(s),
            GateInput::Reviewed => self.reviewed = !self.reviewed,
            GateInput::Remember => self.password_only = !self.password_only,
            GateInput::ToggleRecovery => {
                let stage = if self.stage == Stage::Unlock {
                    Stage::Recover
                } else {
                    Stage::Unlock
                };
                *self = Self {
                    stage,
                    source: stage,
                    password_only: self.password_only,
                    saved: self.saved,
                    ..Self::default()
                };
            }
            GateInput::Visit(stage) => {
                *self = Self {
                    stage,
                    source: stage,
                    password_only: self.password_only,
                    saved: self.saved,
                    report: self.report.take(),
                    ..Self::default()
                };
            }
            GateInput::Chosen(Some(file)) if matches!(self.stage, Stage::File(_)) => {
                self.file = Some(file)
            }
            GateInput::Browse | GateInput::Chosen(_) => {}
            GateInput::Back => {
                self.stage = self.source;
                self.kit = None;
                self.proof = Zeroizing::default();
            }
        }
    }

    /// Require independent kit confirmation before any on-disk cutover.
    pub fn ready(&mut self, device: bool) -> Result<bool, &'static str> {
        if device {
            if self.stage != Stage::Unlock || self.saved != Saved::Retry {
                return Err("Enter your local vault password.");
            }
            if !self.password.is_empty() {
                return Err("Choose Unlock vault to use your password.");
            }
            return Ok(true);
        }
        if let Stage::File(transfer) = self.stage {
            if !self.file.as_ref().is_some_and(|path| path.is_absolute()) {
                return Err("Choose a local file.");
            }
            if Kit::parse(&self.old_kit).is_err() {
                return Err("Enter the complete offline recovery key.");
            }
            if transfer == Transfer::Drill {
                return Ok(true);
            }
            if transfer == Transfer::Restore && !self.reviewed {
                return Err("Confirm that the old installation is retired.");
            }
        }
        if self.password.is_empty() || self.password.len() > 1024 {
            return Err("Enter a password.");
        }
        match self.stage {
            Stage::Inspect => Err("Finish inspecting the profile first."),
            Stage::Unlock | Stage::Resume | Stage::File(Transfer::Backup | Transfer::Drill) => {
                Ok(true)
            }
            Stage::Create | Stage::Upgrade | Stage::Recover | Stage::File(Transfer::Restore) => {
                if self.password.trim().chars().count() < 15 {
                    return Err("Choose a password of at least 15 characters.");
                }
                if self.password != self.repeat {
                    return Err("The passwords differ.");
                }
                if self.stage == Stage::Upgrade && !self.reviewed {
                    return Err("Review and confirm the rollback copy first.");
                }
                if self.stage == Stage::Recover && Kit::parse(&self.old_kit).is_err() {
                    return Err("Enter a complete recovery key.");
                }
                let kit = match Kit::generate() {
                    Ok(value) => value,
                    Err(_) => return Err("Secure randomness unavailable."),
                };
                self.kit = Some(kit.reveal());
                self.stage = Stage::Kit;
                Ok(false)
            }
            Stage::Kit => {
                let matches = self.kit.as_ref().is_some_and(|k| {
                    k.ends_with(self.proof.trim()) && self.proof.trim().len() == 8
                });
                if matches {
                    Ok(true)
                } else {
                    Err("Check the final eight characters of your offline key.")
                }
            }
        }
    }
}

impl Gate {
    /// Use the OS document picker. Only the local UI observes the chosen path.
    pub fn choose_file(&self) -> iced::Task<super::events::Message> {
        use super::events::{Message, Ui};
        let Stage::File(transfer) = self.stage else {
            return iced::Task::none();
        };
        iced::Task::perform(
            async move {
                let dialog = rfd::AsyncFileDialog::new().add_filter("Sillok backup", &["sillok"]);
                let file = if transfer == Transfer::Backup {
                    dialog.set_file_name("Sillok.sillok").save_file().await
                } else {
                    dialog.pick_file().await
                };
                file.map(|handle| handle.path().to_owned())
            },
            |file| Message::Ui(Ui::Gate(GateInput::Chosen(file))),
        )
    }
}
