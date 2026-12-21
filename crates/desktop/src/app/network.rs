//! Remote operations leave the local editor and explicit locking available.

use super::{
    events::{Message, Panel},
    jobs::Job,
    model::App,
    sharing::{Link, Operation, Tab},
};
use iced::Task;
use sillok::local::{
    api::Request,
    network::{Control, Response},
};
use sillok_core::policy::{History, Role};
use sillok_wire::pairing::{Approval, Recipient};
use zeroize::Zeroizing;

impl App {
    /// A panel refresh reads the encrypted local replica. Only explicit commands start remote work.
    pub fn connections(&mut self) -> Task<Message> {
        if self.panel != Panel::Share {
            return Task::none();
        }
        self.link_revision += 1;
        self.call(Job::Connections(self.link_revision), Request::Connections)
    }

    /// Keep a single request in flight, separate from the local write queue.
    fn control(&mut self, command: Control) -> Task<Message> {
        if self.connecting {
            return Task::none();
        }
        self.connecting = true;
        self.error = None;
        self.call(Job::Network, Request::Network(Box::new(command)))
    }

    /// Handle data returned by the authenticated local helper.
    pub fn network_reply(&mut self, value: Response) -> Task<Message> {
        if self.panel != Panel::Share {
            return self.call(Job::Metadata, Request::State);
        }
        let notice = match value {
            Response::Inventory { inventory } => {
                self.share.inventory = Some(inventory);
                "Device list refreshed"
            }
            Response::Browser { .. } => "Complete sign-in in your browser.",
            Response::Enrollment { token } => {
                self.share.enrollment = Zeroizing::new(token);
                "Account code ready. Keep it private."
            }
            Response::Published { scope, pin } => {
                self.share.inventory = None;
                if let Some(c) = &self.share.info {
                    self.share.approval = Approval {
                        stream: scope.stream,
                        pin: &pin,
                        issuer: &c.fingerprint,
                    }
                    .code();
                }
                self.share.choose(scope.archive);
                "Archive keys updated"
            }
            Response::Contact {
                address,
                fingerprint,
            } => {
                self.share.verified = Recipient::parse(&self.share.pair).is_ok_and(|v| {
                    v.address.account == address.account
                        && v.address.device == address.device
                        && v.fingerprint == fingerprint
                });
                if !self.share.verified {
                    return self
                        .fail("The relay key differs from this code. Stop and verify the device.");
                }
                "The full fingerprint matches"
            }
            Response::Done => {
                self.share.inventory = None;
                self.share.remote.clear();
                self.share.proof.clear();
                self.share.name.clear();
                "Request accepted"
            }
        };
        Task::batch([
            self.toast(notice, None),
            self.call(Job::Metadata, Request::State),
        ])
    }

    /// Confirmation belongs to a specific target and is discarded on edits.
    pub fn link(&mut self, action: Link) -> Task<Message> {
        if self.panel != Panel::Share || self.connecting {
            return Task::none();
        }
        self.error = None;
        let form = &mut self.share;
        let pending = form.confirm.take();
        let archive = match form.selected {
            Some(id) => id,
            None => return Task::none(),
        };
        match action {
            Link::Inventory => return self.control(Control::Inventory),
            Link::Tab(tab) => {
                form.tab = tab;
                form.token = Zeroizing::default();
                form.enrollment = Zeroizing::default();
                if tab == Tab::Device {
                    form.load_qr();
                }
                if tab == Tab::Archives {
                    return self.connections();
                }
            }
            Link::Choose(id) => {
                form.choose(id);
                form.approval.clear();
                return self.connections();
            }
            Link::Origin(url) => form.origin = url,
            Link::Subject(value) => form.subject = value,
            Link::Token(secret) => form.token = Zeroizing::new(secret),
            Link::ToggleStrict => {
                if form.strict {
                    form.confirm = Some(Operation::Compatible);
                } else {
                    form.strict = true;
                }
            }
            Link::ManageAccount => {
                let Some(origin) = form
                    .info
                    .as_ref()
                    .filter(|c| c.signed_in)
                    .and_then(|c| c.origin.as_deref())
                else {
                    return self.fail("Sign in to manage your account.");
                };
                let work = super::jobs::Work::Account(origin.to_owned());
                self.connecting = true;
                return self.run(Job::Network, work);
            }
            Link::Connect => {
                let invite = if form.token.is_empty() {
                    None
                } else {
                    Some(std::mem::take(&mut *form.token))
                };
                let command = Control::Connect {
                    origin: form.origin.trim().into(),
                    strict: form.strict,
                    invite,
                };
                return self.control(command);
            }
            Link::Cancel => return self.control(Control::Cancel),
            Link::Sync => return self.control(Control::Sync),
            Link::Transport(quic) => return self.control(Control::Transport { quic }),
            Link::Pair(value) => {
                form.pair = value;
                form.verified = false;
            }
            Link::Check => {
                let address = match Recipient::parse(&form.pair) {
                    Ok(v) => v.address,
                    Err(_) => return self.fail("Paste a complete Sillok device code."),
                };
                return self.control(Control::Contact { address });
            }
            Link::Role(role) => form.role = role,
            Link::History(history) => form.history = history,
            Link::Kind(kind) => form.kind = kind,
            Link::Proof(proof) => form.proof = proof,
            Link::Name(name) => form.name = name,
            Link::Accept => {
                let Some(approval) = form.offer() else {
                    return self.fail("The code does not match any pending invitation.");
                };
                let command = Control::Accept {
                    stream: approval.stream,
                    issuer: approval.issuer.into(),
                    pin: approval.pin.into(),
                    name: form.name.trim().into(),
                    kind: form.kind,
                };
                return self.control(command);
            }
            Link::Git(value) => form.remote = value,
            Link::SaveGit => {
                let remote = Some(form.remote.trim().to_owned());
                return self.control(Control::Git { archive, remote });
            }
            Link::SyncGit => return self.control(Control::SyncGit { archive }),
            Link::Ask(op) => form.confirm = Some(op),
            Link::Confirm => {
                if let Some(op) = pending {
                    return self.authorize(op);
                }
            }
            Link::Back => {}
            Link::CopyDevice => return iced::clipboard::write(form.device.clone()),
            Link::CopyCurrent => match form.current_approval() {
                Some(code) => {
                    let copy = iced::clipboard::write(code.code());
                    return Task::batch([copy, self.toast("Verification code copied", None)]);
                }
                None => return self.fail("Check the current invitation on the sending device."),
            },
            Link::CopyApproval => return iced::clipboard::write(form.approval.clone()),
            Link::ClearCode => {
                form.approval.clear();
                form.enrollment = Zeroizing::default();
            }
        }
        Task::none()
    }

    /// A private archive can go only to a second device under the same account.
    fn authorize(&mut self, operation: Operation) -> Task<Message> {
        let form = &self.share;
        let Some(archive) = form.selected else {
            return Task::none();
        };
        let command = match operation {
            Operation::SignOut => Control::SignOut,
            Operation::Compatible => {
                self.share.strict = false;
                return Task::none();
            }
            Operation::Publish => Control::Publish { archive },
            Operation::Rotate => Control::Rotate { archive },
            Operation::Access {
                account,
                epoch,
                role,
                transfer,
            } => Control::Access {
                archive,
                account,
                epoch,
                role,
                transfer,
            },
            Operation::Remove(address) => Control::Remove { archive, address },
            Operation::Retire(scope) => Control::Retire {
                archive: scope.archive,
                epoch: scope.epoch,
                devices: form.retired(scope.stream).collect(),
            },
            Operation::Revoke(device) => Control::Revoke { device },
            Operation::DisableGit => Control::Git {
                archive,
                remote: None,
            },
            Operation::Enroll => {
                let subject = form.subject.trim();
                Control::InviteAccount {
                    subject: (!subject.is_empty()).then(|| subject.to_owned()),
                }
            }
            Operation::Grant => {
                let recipient = match Recipient::parse(&form.pair) {
                    Ok(v) if form.verified => v,
                    _ => return self.fail("Verify the device first."),
                };
                let shared = self.archive(archive).is_some_and(|a| a.kind == "shared");
                Control::Invite {
                    archive,
                    address: recipient.address,
                    fingerprint: recipient.fingerprint.into(),
                    role: if shared { form.role } else { Role::Owner },
                    history: if shared { form.history } else { History::Full },
                }
            }
        };
        self.control(command)
    }
}
