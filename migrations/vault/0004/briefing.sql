-- A catch-up banner owns no actionable handle. Only individual alerts can be acted on.
CREATE TABLE IF NOT EXISTS briefing (
    briefing_id BLOB NOT NULL CONSTRAINT briefing_pk PRIMARY KEY CHECK(length(briefing_id)=16),
    briefing_through_ms INTEGER NOT NULL,
    briefing_lease_ms INTEGER,
    briefing_attempts INTEGER NOT NULL CHECK(briefing_attempts BETWEEN 1 AND 10),
    briefing_platform_id TEXT,
    briefing_cancel INTEGER NOT NULL DEFAULT 0 CHECK(briefing_cancel IN (0,1))
) WITHOUT ROWID, STRICT;
CREATE INDEX IF NOT EXISTS briefing_expiry_idx ON briefing(briefing_cancel,briefing_through_ms);
CREATE INDEX IF NOT EXISTS briefing_lease_idx ON briefing(briefing_lease_ms) WHERE briefing_cancel=0;
CREATE TABLE IF NOT EXISTS briefing_entry (
    briefing_entry_handle BLOB NOT NULL CONSTRAINT briefing_entry_pk PRIMARY KEY
        CONSTRAINT briefing_entry_alert_fk REFERENCES delivery(delivery_handle) ON DELETE CASCADE,
    briefing_entry_id BLOB NOT NULL CONSTRAINT briefing_entry_group_fk REFERENCES briefing(briefing_id) ON DELETE CASCADE
) WITHOUT ROWID, STRICT;
CREATE INDEX IF NOT EXISTS briefing_entry_group_idx ON briefing_entry(briefing_entry_id);
CREATE TRIGGER IF NOT EXISTS briefing_resolve AFTER UPDATE OF delivery_state ON delivery
    WHEN old.delivery_platform_id='review' AND new.delivery_state<>'submitted' BEGIN
    DELETE FROM briefing_entry WHERE briefing_entry_handle=new.delivery_handle;
END;
CREATE TRIGGER IF NOT EXISTS briefing_close AFTER DELETE ON briefing_entry BEGIN
    UPDATE briefing SET briefing_cancel=1,briefing_lease_ms=NULL WHERE briefing_id=old.briefing_entry_id
        AND NOT EXISTS(SELECT 1 FROM briefing_entry WHERE briefing_entry_id=old.briefing_entry_id);
END;
INSERT INTO store_meta VALUES('vault_revision','4') ON CONFLICT(store_meta_key) DO UPDATE SET store_meta_value='4';
