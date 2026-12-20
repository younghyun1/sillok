//! Alter complete SQLite rows with valid page checksums. The offline
//! verifier must still catch disagreement with immutable signed history.
use super::{
    replica::outbox::Route,
    work_fixtures::{fixture, save},
};
use crate::error::SillokError as Error;
use sillok_core::client::Mutation;
use uuid::Uuid;

#[test]
fn check_work_fields_receipts_and_independent_signature_evidence() -> Result<(), Error> {
    let (_dir, mut vault, s) = match fixture() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let item = Uuid::now_v7();
    let edit = Mutation {
        id: Uuid::now_v7(),
        change: save(item, None, None, "Filed"),
    };
    match vault.commit(s.work, vec![edit], s.now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match vault.configure_mirror(s.work, Some("ssh://example.invalid/private.git")) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let page = match vault.outgoing(s.work, Route::Git) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(page) = page else {
        return Err(super::integrity::invalid());
    };
    let sealed = match page.seal(&vault.device) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match vault.stage(sealed, Route::Git) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match vault.doctor() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for sql in [
        "UPDATE item SET item_title='Unrelated'",
        "UPDATE ledger SET ledger_activity_ms=ledger_activity_ms+1",
        "UPDATE lineage SET lineage_leaf=0",
        "UPDATE archive SET archive_checkpoint=zeroblob(32) WHERE archive_kind='work'",
        "DELETE FROM witness",
        "UPDATE sealed SET sealed_data=zeroblob(40)",
        "UPDATE artifact SET artifact_proof=zeroblob(70)",
        "UPDATE membership SET membership_pin=zeroblob(32)",
        "UPDATE member SET member_role='viewer' WHERE member_archive_id=(SELECT archive_id FROM archive WHERE archive_kind='work')",
    ] {
        match vault.conn.execute_batch("SAVEPOINT simulated_corruption") {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let changed = match vault.conn.execute(sql, []) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert!(changed > 0);
        assert!(
            super::integrity::compare(&vault.conn, &vault).is_err(),
            "missed {sql}"
        );
        match vault
            .conn
            .execute_batch("ROLLBACK TO simulated_corruption; RELEASE simulated_corruption")
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    vault.doctor()
}
