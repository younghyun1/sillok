//! Ephemeral sharing form. Only public identifiers and verification strings may reach the clipboard.

use iced::widget::image::Handle;
use qrcode::{Color, QrCode};
use sillok::local::network::{Connections, Destination, Kind, Peer};
use sillok_core::policy::{History, Role};
use sillok_wire::{
    directory::Address,
    pairing::{Approval, Recipient},
};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Account,
    Archives,
    Invitations,
    Device,
}

#[derive(Clone, Copy)]
pub enum Operation {
    SignOut,
    Publish,
    Rotate,
    Access {
        account: Uuid,
        epoch: i64,
        role: Role,
        transfer: bool,
    },
    Remove(Address),
    Revoke(Uuid),
    Retire(sillok_core::policy::Scope),
    DisableGit,
    Grant,
    Enroll,
    Compatible,
}

impl Operation {
    /// Warn about irreversibility at the point of commitment.
    pub fn warning(self) -> String {
        match self{
            Self::SignOut=>"Remove this session and stop service sync? Local data and the Git configuration stay here.".into(),
            Self::Publish=>"Publish this archive’s encrypted history? The service will see identifiers, sizes and timing.".into(),
            Self::Rotate=>"Create a new epoch key for all current members? Previously distributed keys still open older data.".into(),
            Self::Access{account,transfer:true,..} => format!("Transfer ownership to {account}? Your account becomes an editor. Keys rotate for all devices."),
            Self::Access{account,role,..} => format!("Set all devices of {account} to {role:?} and rotate keys? Historical access stays unchanged."),
            Self::Remove(address)=>format!("Remove device {} and rotate this archive’s key? Its downloaded copies remain readable.",address.device),
            Self::Revoke(id)=>format!("Permanently revoke device {id}? This stops uploads to its archives until an owner rotates their keys. Check that another owner holds a usable copy. Earlier downloads remain readable."),
            Self::Retire(_)=>"Check these device IDs against your records. Remove them from this archive and rotate its key? Already sealed edits that never reached the service will stay isolated here.".into(),
            Self::DisableGit=>"Disconnect this mirror? Existing Git objects stay in the remote repository.".into(),
            Self::Grant=>"Distribute keys to the device below? Previously shared history cannot be recalled.".into(),
            Self::Enroll=>"Create a one-use account invitation? Give the code only to its intended recipient.".into(),
            Self::Compatible=>"Permit a classical TLS 1.3 handshake if hybrid negotiation is unavailable? This weakens transport protection.".into(),
        }
    }
}

#[derive(Clone)]
pub enum Link {
    Tab(Tab),
    Choose(Uuid),
    Origin(String),
    ToggleStrict,
    Token(String),
    Connect,
    ManageAccount,
    Cancel,
    Sync,
    Transport(bool),
    Subject(String),
    Pair(String),
    Check,
    Role(Role),
    History(History),
    Proof(String),
    Name(String),
    Kind(Kind),
    Accept,
    Git(String),
    SaveGit,
    SyncGit,
    Ask(Operation),
    Confirm,
    Back,
    Inventory,
    CopyDevice,
    CopyApproval,
    CopyCurrent,
    ClearCode,
}

pub struct Share {
    pub tab: Tab,
    pub info: Option<Box<Connections>>,
    pub selected: Option<Uuid>,
    pub peers: Vec<Peer>,
    pub origin: String,
    pub strict: bool,
    pub token: Zeroizing<String>,
    pub enrollment: Zeroizing<String>,
    pub subject: String,
    pub remote: String,
    pub pair: String,
    pub verified: bool,
    pub role: Role,
    pub history: History,
    pub approval: String,
    pub proof: String,
    pub name: String,
    pub kind: Kind,
    pub confirm: Option<Operation>,
    pub inventory: Option<sillok_wire::directory::Inventory>,
    pub device: String,
    pub qr: Option<Handle>,
}

impl Default for Share {
    fn default() -> Self {
        Self {
            tab: Tab::Account,
            info: None,
            selected: None,
            peers: Vec::new(),
            origin: String::new(),
            strict: true,
            token: Zeroizing::default(),
            enrollment: Zeroizing::default(),
            subject: String::new(),
            remote: String::new(),
            pair: String::new(),
            verified: false,
            role: Role::Participant,
            history: History::Current,
            approval: String::new(),
            proof: String::new(),
            name: String::new(),
            kind: Kind::Shared,
            confirm: None,
            inventory: None,
            device: String::new(),
            qr: None,
        }
    }
}

impl Share {
    /// Reset any confirmation when changing the targeted archive.
    pub fn choose(&mut self, id: Uuid) {
        self.selected = Some(id);
        self.peers.clear();
        self.confirm = None;
        self.pair.clear();
        self.verified = false;
        self.role = Role::Participant;
        self.history = History::Current;
        self.remote.clear();
    }

    /// Refresh local metadata without clearing in-progress typing.
    pub fn load(&mut self, info: Box<Connections>, address: Address) {
        if !info.signed_in {
            self.inventory = None;
        }
        if self.info.is_none() || info.signed_in {
            if let Some(url) = &info.origin {
                self.origin.clone_from(url);
            }
            self.strict = info.strict;
        }
        let code = Recipient {
            address,
            fingerprint: &info.fingerprint,
        }
        .code();
        if self.device != code {
            self.qr = None;
            self.device = code;
        }
        if self.tab == Tab::Device {
            self.load_qr();
        }
        self.info = Some(info);
    }

    /// Recheck the currently displayed device identifiers when confirming a roster change.
    pub fn retired(&self, stream: Uuid) -> impl Iterator<Item = Uuid> + '_ {
        self.inventory
            .iter()
            .flat_map(|v| v.holds.iter())
            .filter(move |h| h.stream == stream)
            .map(|h| h.device)
    }

    /// The only raster cached by this panel is a public device identifier.
    pub fn load_qr(&mut self) {
        if self.qr.is_some() || self.device.is_empty() {
            return;
        }
        let code = match QrCode::new(self.device.as_bytes()) {
            Ok(qr) => qr,
            Err(_) => return,
        };
        let width = code.width();
        let size = (width + 8) * 4;
        let mut rgba = vec![255u8; size * size * 4];
        for y in 0..width {
            for x in 0..width {
                if code[(x, y)] != Color::Dark {
                    continue;
                }
                for i in 0..4 {
                    let base = (((y + 4) * 4 + i) * size + (x + 4) * 4) * 4;
                    for pixel in rgba[base..base + 16].as_chunks_mut::<4>().0 {
                        pixel[..3].fill(0);
                    }
                }
            }
        }
        self.qr = Some(Handle::from_rgba(size as u32, size as u32, rgba));
    }

    /// Rebuild the public approval only for a pending invitation signed on this device.
    pub fn current_approval(&self) -> Option<Approval<'_>> {
        let (Some(info), Some(dest)) = (&self.info, self.destination()) else {
            return None;
        };
        if dest.service.is_none()
            || dest.devices >= self.peers.len() as i64
            || !self
                .peers
                .iter()
                .any(|p| p.issued == Some(dest.scope.epoch) && p.fingerprint == info.fingerprint)
        {
            return None;
        }
        Some(Approval {
            stream: dest.scope.stream,
            issuer: &info.fingerprint,
            pin: &dest.pin,
        })
    }

    /// Resolve the current target from the latest local view.
    pub fn destination(&self) -> Option<&Destination> {
        self.info.as_ref().and_then(|c| {
            c.archives
                .iter()
                .find(|a| Some(a.scope.archive) == self.selected)
        })
    }

    /// Reject a valid code for another device or another roster.
    pub fn offer(&self) -> Option<Approval<'_>> {
        let candidate = match Approval::parse(&self.proof) {
            Ok(v) => v,
            Err(_) => return None,
        };
        let offers = match &self.info {
            Some(i) => &i.invitations,
            None => return None,
        };
        if offers.iter().any(|o| {
            o.scope.stream == candidate.stream
                && o.fingerprint == candidate.issuer
                && o.pin == candidate.pin
        }) {
            Some(candidate)
        } else {
            None
        }
    }
}
