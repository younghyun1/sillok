-- A roster change can discard projected items before the OS acknowledges
-- withdrawal. Keep just the opaque cancellation routing data until then.
CREATE TABLE retired_alert (
    retired_alert_handle BLOB PRIMARY KEY CHECK(length(retired_alert_handle)=16),
    retired_alert_platform TEXT
) WITHOUT ROWID, STRICT;
CREATE INDEX ledger_replay_idx ON ledger(ledger_archive_id,ledger_sequence) WHERE ledger_body IS NOT NULL;
CREATE TRIGGER retire_alert AFTER DELETE ON delivery
    WHEN old.delivery_state IN ('cancel','reserved','claimed','submitted','failed')
        AND old.delivery_platform_id IS NOT 'review' BEGIN
    INSERT OR IGNORE INTO retired_alert VALUES(old.delivery_handle,old.delivery_platform_id);
END;
UPDATE store_meta SET store_meta_value='6' WHERE store_meta_key='vault_revision';
