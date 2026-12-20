-- A late completion belongs to its actual local day in the activity rail.
CREATE INDEX IF NOT EXISTS ledger_activity_idx ON ledger(ledger_activity_ms DESC,ledger_id DESC) WHERE ledger_item_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS ledger_item_activity_idx ON ledger(ledger_archive_id,ledger_item_id,ledger_activity_ms,ledger_id);

-- Seek through the planned section before considering the unplanned backlog.
CREATE INDEX IF NOT EXISTS item_today_idx ON item(item_lane,-item_updated_ms,item_archive_id,item_id)
    WHERE item_reason IS NULL AND item_status<>'completed';
CREATE INDEX IF NOT EXISTS item_scope_today_idx ON item(item_archive_id,item_lane,-item_updated_ms,item_id)
    WHERE item_reason IS NULL AND item_status<>'completed';

-- A winning revision replaces its predecessor in the same transaction.
CREATE TRIGGER IF NOT EXISTS schedule_project AFTER INSERT ON schedule WHEN new.schedule_current=1
BEGIN
    UPDATE item SET item_scheduled=new.schedule_enabled
    WHERE item_archive_id=new.schedule_archive_id AND item_id=new.schedule_item_id AND item_scheduled<>new.schedule_enabled;
END;
CREATE INDEX IF NOT EXISTS delivery_submitted_idx ON delivery(delivery_fire_ms,delivery_handle) WHERE delivery_state='submitted';
CREATE INDEX IF NOT EXISTS delivery_live_expiry_idx ON delivery(delivery_expires_ms) WHERE delivery_state IN ('submitted','claimed','failed');

-- The badge reads at most two totals per archive, even with a large disconnected import.
CREATE TRIGGER IF NOT EXISTS outbox_added AFTER INSERT ON outbox BEGIN
    UPDATE destination SET destination_pending=destination_pending+1
    WHERE destination_archive_id=new.outbox_archive_id AND destination_kind=new.outbox_kind;
END;
CREATE TRIGGER IF NOT EXISTS outbox_removed AFTER DELETE ON outbox BEGIN
    UPDATE destination SET destination_pending=destination_pending-1
    WHERE destination_archive_id=old.outbox_archive_id AND destination_kind=old.outbox_kind;
END;

INSERT INTO store_meta VALUES('vault_revision','1') ON CONFLICT(store_meta_key) DO UPDATE SET store_meta_value='1';
