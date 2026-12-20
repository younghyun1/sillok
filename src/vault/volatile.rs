//! The worker owns one bounded in-memory SQLite image. Only authenticated blocks leave WASM.
use super::{credentials, schema};
use crate::{
    domain::{id::ArchiveId, time::Timestamp},
    error::SillokError as Error,
    storage::sqlite::{meta, schema as original},
};
use rusqlite::{Connection, serialize::Data};
use sillok_wire::device::Device;
use std::path::Path;
use uuid::Uuid;

/// Exactly one worker can publish this profile at a time, guarded by a Web Lock and generation CAS.
pub struct Vault {
    pub(crate) conn: Connection,
    pub(crate) device: Device,
    pub(crate) account: Uuid,
    pub(crate) work: Uuid,
    pub(crate) personal: Uuid,
    profile: Uuid,
}

/// 8192 SQLite pages. The limit is checked before allocating an import and again before sealing it.
pub const MAX_IMAGE: usize = 32 * 1024 * 1024;

impl Vault {
    /// Accept only an image authenticated by the caller. No filesystem, network or OS identity access.
    pub fn memory(profile: Uuid, image: Option<&[u8]>) -> Result<Self, Error> {
        let mut conn = match Connection::open_in_memory() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if let Some(data) = image {
            if data.len() > MAX_IMAGE || data.is_empty() || !data.len().is_multiple_of(4096) {
                return Err(sillok_core::Error::Limit.into());
            }
            match conn.deserialize_read_exact("main", data, data.len(), false) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        let settings="PRAGMA page_size=4096; PRAGMA max_page_count=8192; PRAGMA journal_mode=MEMORY;
            PRAGMA temp_store=MEMORY; PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON;
            PRAGMA cache_size=-1024; PRAGMA mmap_size=0;";
        match conn.execute_batch(settings) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        conn.set_prepared_statement_cache_capacity(32);
        if image.is_none() {
            let tx = match conn.transaction() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            match original::create(&tx) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            let info = meta::StoreInfo {
                archive_id: ArchiveId::new_v7(),
                created_at: Timestamp::now(),
            };
            match meta::write_info(&tx, info) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match schema::initialize(&tx, Path::new(""), profile) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match tx.commit() {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        match super::accelerators::open(&mut conn, profile) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let (account, device) = match credentials::identity(&conn) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let (work, personal) = match conn.query_row(
            "SELECT w.archive_id,p.archive_id FROM archive w,archive p
            WHERE w.archive_kind='work' AND p.archive_kind='personal'",
            [],
            |r| <(Uuid, Uuid)>::try_from(r),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            conn,
            device,
            account,
            work,
            personal,
            profile,
        })
    }

    /// Avoid serializing SQLite after read-only operations.
    pub fn changes(&self) -> u64 {
        self.conn.total_changes()
    }

    /// Borrow the memory image only during the encrypted checkpoint.
    pub fn image(&mut self) -> Result<Data<'_>, Error> {
        let data = match self.conn.serialize("main") {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if data.len() > MAX_IMAGE {
            return Err(sillok_core::Error::Limit.into());
        }
        Ok(data)
    }

    pub fn account(&self) -> Uuid {
        self.account
    }
    pub fn device(&self) -> Uuid {
        self.device.id
    }
    pub fn personal(&self) -> Uuid {
        self.personal
    }
    pub fn work(&self) -> Uuid {
        self.work
    }
    pub fn profile(&self) -> Uuid {
        self.profile
    }
    pub fn signer(&self) -> &Device {
        &self.device
    }

    /// A closed worker discards the entire WASM heap after releasing the connection.
    pub fn doctor(&self) -> Result<(), Error> {
        let result = match self
            .conn
            .query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if result != "ok" {
            return Err(Error::datashape("integrity", "Browser storage is damaged."));
        }
        match super::accelerators::verify(&self.conn) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        schema::verify(&self.conn, self.profile)
    }
}
