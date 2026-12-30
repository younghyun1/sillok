//! Human-approved enrollment. Install all authorized history credentials and the current baseline atomically.

use super::{
    install::{initialize, install},
    keys,
};
use crate::{
    error::SillokError as Error,
    local::network::{Kind, Offer},
    vault::{commit::Session, profile::Vault},
};
use jiff::Timestamp;
use rusqlite::params;
use sillok_core::{
    Error as Domain,
    policy::{History, Role},
    task::valid,
};
use sillok_wire::{
    admission::{Granted, Introduction},
    directory::Address,
};

/// The live device, archive name and type are checked again after the service accepts the packet.
pub struct Enrollment {
    pub kind: Kind,
    pub name: String,
    pub granted: Granted,
}

impl Vault {
    /// Cache offer metadata only. Grant packets are freshly retrieved and checked at acceptance.
    pub fn offer(&mut self, intro: &Introduction) -> Result<(), Error> {
        let grant = match &intro.admission.grant {
            Some(value) => value,
            None => return Err(Domain::Denied.into()),
        };
        let inv = &grant.invitation;
        if inv.device != self.device.id || inv.account != self.account {
            return Err(Domain::Denied.into());
        }
        let offer = Offer {
            scope: inv.next,
            id: inv.id,
            issuer: Address {
                account: intro.admission.issuer.account,
                device: inv.owner,
            },
            fingerprint: intro.fingerprint.clone(),
            pin: intro.pin.clone(),
            role: inv.role,
            history: inv.history,
            expires_ms: inv.expires.as_millisecond(),
        };
        let head = match serde_json::to_vec(&intro.head) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let bytes = match serde_json::to_vec(&offer) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match tx.execute(
            "DELETE FROM invitation WHERE invitation_expires_ms<=?1",
            [Timestamp::now().as_millisecond()],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let changed=match tx.execute("INSERT INTO invitation VALUES(?1,?2,?3,?4,?5) ON CONFLICT(invitation_stream_id) DO UPDATE SET
            invitation_id=?2,invitation_head=?3,invitation_offer=?4,invitation_expires_ms=?5 WHERE invitation_offer<>?4",
            params![inv.next.stream,inv.id,head,bytes,offer.expires_ms]) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let count: i64 = match tx.query_row("SELECT count(*) FROM invitation", [], |r| r.get(0)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if count > 256 {
            return Err(Domain::Limit.into());
        }
        if changed != 0 {
            match tx.execute(
                "UPDATE profile SET profile_generation=profile_generation+1",
                [],
            ) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// Private archives are eligible only for the account's own full-history devices.
    pub fn check_enrollment(&self, enrollment: &Enrollment) -> Result<(), Error> {
        let grant = &enrollment.granted;
        let (doc, _) = match grant.epochs.last() {
            Some(value) => value,
            None => return Err(Domain::Denied.into()),
        };
        let member = match doc.roster.member(self.account, self.device.id) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if member.identity != self.device.identity() || !valid(&enrollment.name, 96) {
            return Err(Domain::Denied.into());
        }
        if enrollment.kind != Kind::Shared
            && (grant.history != History::Full
                || grant.issuer != self.account
                || grant.epochs.iter().any(|(signed, _)| {
                    signed
                        .roster
                        .members
                        .iter()
                        .any(|m| m.account != self.account || m.role != Role::Owner)
                }))
        {
            return Err(Domain::Denied.into());
        }
        let slot = match enrollment.kind {
            Kind::Personal => self.personal,
            Kind::Work => self.work,
            Kind::Private | Kind::Shared => {
                let count: i64 =
                    match self
                        .conn
                        .query_row("SELECT count(*) FROM archive", [], |r| r.get(0))
                    {
                        Ok(value) => value,
                        Err(error) => return Err(error.into()),
                    };
                if count >= 256 {
                    return Err(Domain::Limit.into());
                }
                return Ok(());
            }
        };
        match self.empty_slot(slot) {
            Ok(true) => Ok(()),
            Ok(false) => Err(Error::operation(
                "nonempty_archive",
                "An existing archive cannot be replaced. Choose a new vault or a separate list.",
            )),
            Err(error) => Err(error),
        }
    }

    /// An empty-looking list can still have private drafts, history or a remote identity.
    pub(super) fn empty_slot(&self, slot: uuid::Uuid) -> Result<bool, Error> {
        let used: bool = match self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM ledger WHERE ledger_archive_id=?1)
            OR EXISTS(SELECT 1 FROM membership WHERE membership_archive_id=?1)
            OR EXISTS(SELECT 1 FROM destination WHERE destination_archive_id=?1)
            OR EXISTS(SELECT 1 FROM draft WHERE draft_archive_id=?1)",
            [slot],
            |r| r.get(0),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(!used)
    }

    /// Subsequent signed rotations follow the invitation epoch before any new events are downloaded.
    pub fn join(&mut self, enrollment: Enrollment, now: Timestamp) -> Result<(), Error> {
        match self.check_enrollment(&enrollment) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let Enrollment {
            kind,
            name,
            granted,
        } = enrollment;
        let Granted {
            head,
            epochs,
            baseline,
            history,
            issuer,
            ..
        } = granted;
        let id = head.scope.archive;
        let (current, _) = match epochs.last() {
            Some(value) => value,
            None => return Err(Domain::Denied.into()),
        };
        let first = current.roster.scope;
        let pin = match current.pin() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let tx = match self.conn.transaction() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if matches!(kind, Kind::Work | Kind::Personal) {
            match tx.execute("DELETE FROM archive WHERE archive_kind=?1", [kind.label()]) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        match tx.execute("INSERT INTO archive(archive_id,archive_name,archive_kind,archive_stream_id,archive_epoch,archive_checkpoint,archive_partial)
            VALUES(?1,?2,?3,?4,?5,?6,?7)",params![id,name,kind.label(),first.stream,first.epoch,pin,history==History::Current]) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        for (doc, key) in epochs {
            match install(&tx, &doc, &key) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        match keys::connect(&tx, head) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if let Some(state) = baseline {
            let session = Session {
                account: self.account,
                work: self.work,
                now,
                local: false,
                epoch: None,
            };
            match initialize(&tx, state, session, id, issuer) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        if kind == Kind::Work {
            match tx.execute(
                "UPDATE store_meta SET store_meta_value=?1 WHERE store_meta_key='archive_id'",
                [id.to_string()],
            ) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        match tx.execute(
            "DELETE FROM invitation WHERE invitation_stream_id=?1",
            [first.stream],
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match tx.commit() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match kind {
            Kind::Work => {
                self.work = id;
                #[cfg(not(target_arch = "wasm32"))]
                if let Err(error) =
                    crate::vault::inbox::prepare(self.path(), self.profile(), &self.device, id)
                {
                    tracing::warn!(
                        code = error.code(),
                        "Could not refresh locked submission address"
                    );
                }
            }
            Kind::Personal => self.personal = id,
            _ => {}
        }
        Ok(())
    }
}
