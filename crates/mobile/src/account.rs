//! The app uses the system browser for passkeys and MFA. Verifiers and tokens stay inside Rust.
use crate::{
    error::{Fault, Result, id},
    gate::Mobile,
};
use sillok::local::{
    api::{Reply, Request},
    network::{Connections, Control, Response},
};
use sillok_wire::{
    directory::Address,
    pairing::Recipient,
    push::{Registration, Service},
};

#[derive(uniffi::Record)]
pub struct AccountState {
    pub origin: Option<String>,
    pub signed_in: bool,
    pub online: bool,
    pub strict: bool,
    pub quic: bool,
    pub active_quic: bool,
    pub issue: Option<String>,
    pub code: String,
    pub destinations: Vec<Destination>,
    pub offers: Vec<Offer>,
}

#[derive(uniffi::Record)]
pub struct Destination {
    pub archive: String,
    pub published: bool,
    pub queued: i64,
    pub isolated: i64,
    pub applied: i64,
    pub devices: i64,
    pub last_ms: Option<i64>,
    pub issue: Option<String>,
}

#[derive(uniffi::Record)]
pub struct Offer {
    pub stream: String,
    pub issuer: String,
    pub role: String,
    pub history: String,
    pub expires_ms: i64,
}

impl Mobile {
    pub(crate) async fn info(&self) -> Result<Box<Connections>> {
        match self.request(Request::Connections).await {
            Ok(Reply::Connections(c)) => Ok(c),
            Err(error) => Err(error),
            _ => Err(Fault::Failed),
        }
    }

    pub(crate) async fn control(&self, operation: Control) -> Result<Response> {
        match self.request(Request::Network(Box::new(operation))).await {
            Ok(Reply::Network(r)) => Ok(r),
            Err(error) => Err(error),
            _ => Err(Fault::Failed),
        }
    }

    pub(crate) async fn done(&self, operation: Control) -> Result<()> {
        match self.control(operation).await {
            Ok(Response::Done) => Ok(()),
            Err(error) => Err(error),
            _ => Err(Fault::Failed),
        }
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Mobile {
    /// Load only while Settings is visible.
    pub async fn security(&self) -> Result<Vec<String>> {
        let reply = match self.request(Request::Security).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match reply {
            Reply::Security(layers) => Ok(layers.iter().map(|layer| layer.line()).collect()),
            _ => Err(Fault::Failed),
        }
    }
    /// Local receipts distinguish service acceptance from actual application by another device.
    pub async fn account(&self) -> Result<AccountState> {
        let state = match self.state().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let info = match self.info().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let code = Recipient {
            address: Address {
                account: state.account,
                device: state.device,
            },
            fingerprint: &info.fingerprint,
        }
        .code();
        let destinations = info
            .archives
            .into_iter()
            .map(|entry| Destination {
                archive: entry.scope.archive.to_string(),
                published: entry.service.is_some(),
                queued: entry.queued,
                isolated: entry.isolated,
                applied: entry.applied,
                devices: entry.devices,
                last_ms: entry.last_ms,
                issue: entry.error,
            })
            .collect();
        let offers = info
            .invitations
            .into_iter()
            .map(|v| Offer {
                stream: v.scope.stream.to_string(),
                issuer: v.fingerprint,
                role: format!("{:?}", v.role),
                history: format!("{:?}", v.history),
                expires_ms: v.expires_ms,
            })
            .collect();
        Ok(AccountState {
            origin: info.origin,
            signed_in: info.signed_in,
            online: info.online,
            strict: info.strict,
            quic: info.quic,
            active_quic: info.active_quic,
            issue: info.error,
            code,
            destinations,
            offers,
        })
    }

    pub async fn login(&self, origin: String, strict: bool, token: String) -> Result<String> {
        let invite = (!token.is_empty()).then_some(token);
        let response = match self
            .control(Control::MobileConnect {
                origin,
                strict,
                invite,
            })
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match response {
            Response::Browser { url } => Ok(url),
            _ => Err(Fault::Failed),
        }
    }

    pub async fn callback(&self, url: Option<String>) -> Result<()> {
        let command = match url {
            Some(url) => Control::Callback { url },
            None => Control::Cancel,
        };
        self.done(command).await
    }

    /// Foreground uses one hint stream. Background work has an explicit, bounded catch-up method.
    pub async fn standby(&self, paused: bool) -> Result<()> {
        self.done(Control::Standby { paused }).await
    }

    pub async fn synchronize(&self, background: bool) -> Result<()> {
        self.done(if background {
            Control::CatchUp
        } else {
            Control::Sync
        })
        .await
    }

    pub async fn transport(&self, quic: bool) -> Result<()> {
        self.done(Control::Transport { quic }).await
    }

    pub async fn push(&self, apple: bool, token: Option<String>) -> Result<()> {
        let service = if apple { Service::Apns } else { Service::Fcm };
        self.done(Control::Push {
            registration: token.map(|token| Registration { service, token }),
        })
        .await
    }

    pub async fn logout(&self) -> Result<()> {
        self.done(Control::SignOut).await
    }

    pub async fn revoke(&self, device: String) -> Result<()> {
        let device = match id(&device) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        self.done(Control::Revoke { device }).await
    }

    /// The code is returned only to the initiating screen, never to a log or notification.
    pub async fn invite_account(&self, subject: String) -> Result<String> {
        let subject = (!subject.is_empty()).then_some(subject);
        match self.control(Control::InviteAccount { subject }).await {
            Ok(Response::Enrollment { token }) => Ok(token),
            Err(error) => Err(error),
            _ => Err(Fault::Failed),
        }
    }
}
