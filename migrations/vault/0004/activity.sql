-- The same event ID can legally appear in two archives at the same time.
-- Include the archive in the seek key so every continuation is total.
DROP INDEX IF EXISTS ledger_activity_idx;
CREATE INDEX ledger_activity_idx ON ledger(ledger_activity_ms DESC,ledger_id DESC,ledger_archive_id DESC)
    WHERE ledger_item_id IS NOT NULL;

-- Inspector history is local arrival order, independent of occurrence time and backfills.
CREATE INDEX ledger_history_idx ON ledger(ledger_archive_id,ledger_item_id,ledger_sequence)
    WHERE ledger_item_id IS NOT NULL;

UPDATE store_meta SET store_meta_value='8' WHERE store_meta_key='vault_revision';
