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
    Kit,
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
    Reviewed,
}

#[derive(Default)]
pub struct Gate {
    pub stage: Stage,
    pub source: Stage,
    pub report: Option<Inspection>,
    pub password: Zeroizing<String>,
    pub repeat: Zeroizing<String>,
    pub old_kit: Zeroizing<String>,
    pub proof: Zeroizing<String>,
    pub kit: Option<Zeroizing<String>>,
    pub remember: bool,
    pub reviewed: bool,
}

impl Gate {
    /// Derive the initial screen from read-only local inspection.
    pub fn found(&mut self, report: Inspection) {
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
            GateInput::Remember => self.remember = !self.remember,
            GateInput::ToggleRecovery => {
                let stage = if self.stage == Stage::Unlock {
                    Stage::Recover
                } else {
                    Stage::Unlock
                };
                *self = Self {
                    stage,
                    source: stage,
                    ..Self::default()
                };
            }
            GateInput::Back => {
                self.stage = self.source;
                self.kit = None;
                self.proof = Zeroizing::default();
            }
        }
    }

    /// Require independent kit confirmation before any on-disk cutover.
    pub fn ready(&mut self, device: bool) -> Result<bool, &'static str> {
        if device && self.stage == Stage::Unlock {
            return Ok(true);
        }
        if self.password.is_empty() || self.password.len() > 1024 {
            return Err("Enter a password.");
        }
        match self.stage {
            Stage::Inspect => Err("Finish inspecting the profile first."),
            Stage::Unlock | Stage::Resume => Ok(true),
            Stage::Create | Stage::Upgrade | Stage::Recover => {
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
