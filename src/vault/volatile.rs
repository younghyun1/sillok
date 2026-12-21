//! The worker owns one bounded in-memory SQLite image. Only authenticated blocks leave WASM.
use super::{
    browser_limits::{MAX_IMAGE, PAGE_BYTES},
    credentials, schema,
};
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
    pub(super) daily_work: Option<super::statistics::WorkDays>,
    pub(crate) device: Device,
    pub(crate) account: Uuid,
    pub(crate) work: Uuid,
    pub(crate) personal: Uuid,
    profile: Uuid,
}

/// Deserialization reopens the main database, so configure the growth limit on the final pager.
fn configure(conn: &Connection) -> Result<(), Error> {
    match conn.execute_batch("PRAGMA page_size=4096; PRAGMA journal_mode=MEMORY;
        PRAGMA temp_store=MEMORY; PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON;
        PRAGMA cache_size=-1024; PRAGMA mmap_size=0;") {
        Ok(()) => {}
        Err(error) => return Err(error.into()),
    }
    let pages = (MAX_IMAGE / PAGE_BYTES) as i64;
    match conn.pragma_update_and_check(None, "max_page_count", pages, |row| row.get::<_, i64>(0)) {
        Ok(bound) if bound == pages => Ok(()),
        Ok(_) => Err(sillok_core::Error::Limit.into()),
        Err(error) => Err(error.into()),
    }
}

/// A new :memory: database uses separate pages. Move it into SQLite's resizable memory VFS
/// once, while it is still small, so sealing each changed block can borrow the same buffer.
fn make_contiguous(conn: &mut Connection) -> Result<(), Error> {
    let image = match conn.serialize("main") {
        Ok(Data::Owned(image)) => image,
        Ok(Data::Shared(_)) => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    match conn.deserialize("main", image, false) {
        Ok(()) => configure(conn),
        Err(error) => Err(error.into()),
    }
}

impl Vault {
    /// Accept only an image authenticated by the caller. No filesystem, network or OS identity access.
    pub fn memory(profile: Uuid, image: Option<&[u8]>) -> Result<Self, Error> {
        let mut conn = match Connection::open_in_memory() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if let Some(data) = image {
            if data.len() > MAX_IMAGE || data.is_empty() || !data.len().is_multiple_of(PAGE_BYTES) {
                return Err(sillok_core::Error::Limit.into());
            }
            match conn.deserialize_read_exact("main", data, data.len(), false) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        match configure(&conn) {
            Ok(()) => {}
            Err(error) => return Err(error),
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
            match make_contiguous(&mut conn) {
                Ok(()) => {}
                Err(error) => return Err(error),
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
            daily_work: None,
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
        super::integrity::verify(self)
    }
}
