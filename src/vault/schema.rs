//! Version four inherits the Work projection and adds isolated local archives.

use super::archive;
#[cfg(not(target_arch = "wasm32"))]
use super::files;
use crate::{
    error::SillokError as Error,
    storage::sqlite::{events, meta},
};
use rusqlite::{Connection, params};
use sillok_wire::device::Device;
use std::path::Path;
use uuid::Uuid;

pub const VAULT_VERSION: &str = "4";

/// All new DDL runs inside the caller's one-shot transaction.
pub fn initialize(conn: &Connection, _path: &Path, profile: Uuid) -> Result<(), Error> {
    match conn.execute_batch(include_str!("../../migrations/vault/0004/identity.sql")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute_batch(include_str!("../../migrations/vault/0004/items.sql")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute_batch(include_str!("../../migrations/vault/0004/schedule.sql")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute_batch(include_str!("../../migrations/vault/0004/sync.sql")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match replica(conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match super::accelerators::install(conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match conn.execute("CREATE INDEX event_version_idx ON event(event_record_id,event_recorded_at_ms DESC,event_id DESC)",[]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let info = match meta::read_info(conn) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let work = Uuid::from_bytes(info.archive_id.as_bytes());
    let account = Uuid::now_v7();
    let device = match Device::generate(Uuid::now_v7()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    #[cfg(not(target_arch = "wasm32"))]
    let config = match files::sidecar(_path, ".sync.json") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    #[cfg(not(target_arch = "wasm32"))]
    let state = match files::sidecar(_path, ".sync.state.json") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    #[cfg(target_arch = "wasm32")]
    let (config, state) = (None::<Vec<u8>>, None::<Vec<u8>>);
    let count = match events::count(conn) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let saved=device.persist(|signing,checkpoint,receiver|conn.execute(
        "INSERT INTO profile(profile_id,profile_account_id,profile_device_id,profile_signer,profile_checkpoint_signer,profile_receiver,profile_legacy_config,profile_legacy_state,profile_legacy_count)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![profile,account,device.id,signing,checkpoint,receiver,config,state,count as i64]));
    match saved {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match archive::create(conn, work, "Work", "work", account, &device) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match archive::create(
        conn,
        Uuid::now_v7(),
        "Personal",
        "personal",
        account,
        &device,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match index_work(conn, work, account) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match super::search_index::build(conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match conn.execute("INSERT INTO store_meta VALUES('store_version',?1) ON CONFLICT(store_meta_key) DO UPDATE SET store_meta_value=excluded.store_meta_value",[VAULT_VERSION]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match meta::write_revision(conn) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match conn.pragma_update(None, "user_version", 4) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Populate the unified index in set operations. Original events are referenced, never re-encoded.
fn index_work(conn: &Connection, work: Uuid, account: Uuid) -> Result<(), Error> {
    match conn.execute("INSERT INTO ledger(ledger_archive_id,ledger_id,ledger_item_id,ledger_author_id,ledger_recorded_ms,ledger_legacy_id,ledger_priority,ledger_local,ledger_activity_ms,ledger_label)
        SELECT ?1,event_id,event_record_id,?2,event_recorded_at_ms,event_id,0,1,event_occurred_at_ms,event_kind FROM event ORDER BY event_seq",params![work,account]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute("INSERT INTO item(item_archive_id,item_id,item_version,item_kind,item_title,item_purpose,item_note,item_status,item_reason,item_parent_id,item_created_ms,item_updated_ms,item_repository)
        SELECT ?1,record_id,(SELECT event_id FROM event WHERE event_record_id=record_id ORDER BY event_recorded_at_ms DESC,event_id DESC LIMIT 1),
        record_kind,record_text,record_purpose,record_note,coalesce(record_prior_status,record_status),record_retraction_reason,record_parent_record_id,
        record_created_at_ms,record_updated_at_ms,coalesce(work_context_git_root,work_context_cwd)
        FROM record JOIN work_context ON record_work_context_id=work_context_id",[work]) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match conn.execute(
        "INSERT INTO item_tag SELECT ?1,record_tag_record_id,record_tag_text FROM record_tag",
        [work],
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Verify the encrypted identity so a swapped header cannot open an unrelated database.
pub fn verify(conn: &Connection, profile: Uuid) -> Result<(), Error> {
    let (version, revision) = match meta::read_versions(conn) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if version.as_deref() != Some(VAULT_VERSION)
        || revision != crate::storage::sqlite::schema::SCHEMA_REV
    {
        return Err(Error::datashape(
            "unsupported_vault",
            "unsupported vault schema",
        ));
    }
    let actual = match conn.query_row("SELECT profile_id FROM profile", [], |row| {
        row.get::<_, Uuid>(0)
    }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if actual != profile {
        return Err(Error::operation(
            "profile_mismatch",
            "incorrect profile key file",
        ));
    }
    Ok(())
}

/// Install only additive encrypted replication indexes when opening an earlier v4 development profile.
pub(super) fn replica(conn: &Connection) -> Result<(), Error> {
    let eligible = match conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('member') WHERE name='member_eligible_ms')",
        [],
        |row| row.get::<_, bool>(0),
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !eligible {
        match conn.execute_batch(&format!(
            "ALTER TABLE member ADD COLUMN member_eligible_ms INTEGER NOT NULL DEFAULT {}",
            jiff::Timestamp::MIN.as_millisecond()
        )) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    match conn.execute_batch(include_str!("../../migrations/vault/0004/replica.sql")) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
