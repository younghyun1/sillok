//! A grant needs an independently verified device fingerprint and an explicit history choice.
use crate::{
    error::{Fault, Result, id},
    gate::Mobile,
};
use sillok::local::{
    api::{Reply, Request},
    network::{Control, Kind, Response},
};
use sillok_core::policy::{History, Role};
use sillok_wire::{
    directory::Address,
    pairing::{Approval, Recipient},
};

#[derive(uniffi::Record)]
pub struct Participant {
    pub account: String,
    pub device: String,
    pub role: String,
    pub fingerprint: String,
}

#[derive(uniffi::Enum)]
pub enum Permission {
    Viewer,
    Participant,
    Editor,
    OwnDevice,
}

#[derive(uniffi::Enum)]
pub enum GrantHistory {
    Current,
    Full,
    New,
}

#[derive(uniffi::Enum)]
pub enum BookKind {
    Work,
    Personal,
    Private,
    Shared,
}

impl Mobile {
    /// Display an approval code tied to this exact signed roster, including the admitting epoch.
    async fn publish_change(&self, command: Control) -> Result<String> {
        let info = match self.info().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let response = match self.control(command).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Response::Published { scope, pin } = response else {
            return Err(Fault::Failed);
        };
        Ok(Approval {
            stream: scope.stream,
            pin: &pin,
            issuer: &info.fingerprint,
        }
        .code())
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    pub async fn members(&self, archive: String) -> Result<Vec<Participant>> {
        let archive = match id(&archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let reply = match self.request(Request::Members(archive)).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Reply::Members(peers) = reply else {
            return Err(Fault::Failed);
        };
        Ok(peers
            .into_iter()
            .map(|p| Participant {
                account: p.address.account.to_string(),
                device: p.address.device.to_string(),
                role: format!("{:?}", p.role),
                fingerprint: p.fingerprint,
            })
            .collect())
    }

    pub async fn publish(&self, archive: String) -> Result<()> {
        let archive = match id(&archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match self.publish_change(Control::Publish { archive }).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }

    pub async fn rotate(&self, archive: String) -> Result<()> {
        let archive = match id(&archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match self.publish_change(Control::Rotate { archive }).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }

    pub async fn remove(&self, archive: String, account: String, device: String) -> Result<()> {
        let archive = match id(&archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let account = match id(&account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let device = match id(&device) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match self
            .publish_change(Control::Remove {
                archive,
                address: Address { account, device },
            })
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }

    /// Decode a QR or pasted code and compare the whole key with the authenticated directory.
    pub async fn verify(&self, code: String) -> Result<String> {
        let recipient = match Recipient::parse(&code) {
            Ok(value) => value,
            Err(_) => return Err("Scan a Sillok device code.".into()),
        };
        let response = match self
            .control(Control::Contact {
                address: recipient.address,
            })
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match response {
            Response::Contact {
                address,
                fingerprint,
            } if address.account == recipient.address.account
                && address.device == recipient.address.device
                && fingerprint == recipient.fingerprint =>
            {
                Ok(fingerprint)
            }
            _ => Err(Fault::Trust),
        }
    }

    /// Re-compare with the directory inside the signed rotation, even if the screen verified earlier.
    pub async fn grant(
        &self,
        archive: String,
        code: String,
        permission: Permission,
        history: GrantHistory,
    ) -> Result<String> {
        let archive = match id(&archive) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let target = match Recipient::parse(&code) {
            Ok(value) => value,
            Err(_) => return Err(Fault::Trust),
        };
        let role = match permission {
            Permission::Viewer => Role::Viewer,
            Permission::Participant => Role::Participant,
            Permission::Editor => Role::Editor,
            Permission::OwnDevice => Role::Owner,
        };
        let history = match history {
            GrantHistory::Full => History::Full,
            GrantHistory::Current => History::Current,
            GrantHistory::New => History::New,
        };
        self.publish_change(Control::Invite {
            archive,
            address: target.address,
            fingerprint: target.fingerprint.into(),
            role,
            history,
        })
        .await
    }

    /// Accept only a pending invitation identified by the displayed stream and independent proof.
    pub async fn accept(
        &self,
        stream: String,
        proof: String,
        name: String,
        kind: BookKind,
    ) -> Result<()> {
        let stream = match id(&stream) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let approval = match Approval::parse(&proof) {
            Ok(value) if value.stream == stream => value,
            _ => return Err(Fault::Trust),
        };
        let info = match self.info().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !info.invitations.iter().any(|v| {
            v.scope.stream == stream && v.pin == approval.pin && v.fingerprint == approval.issuer
        }) {
            return Err(Fault::Trust);
        }
        let kind = match kind {
            BookKind::Personal => Kind::Personal,
            BookKind::Work => Kind::Work,
            BookKind::Private => Kind::Private,
            BookKind::Shared => Kind::Shared,
        };
        self.done(Control::Accept {
            stream,
            issuer: approval.issuer.into(),
            pin: approval.pin.into(),
            name,
            kind,
        })
        .await
    }
}
