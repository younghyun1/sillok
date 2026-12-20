-- Acknowledgement is per device and never edits authored evidence.
CREATE TABLE IF NOT EXISTS review (
    review_sequence INTEGER PRIMARY KEY REFERENCES ledger(ledger_sequence) ON DELETE CASCADE,
    review_archive_id BLOB NOT NULL,
    review_operation_id BLOB NOT NULL,
    CONSTRAINT review_ledger_fk FOREIGN KEY(review_archive_id,review_operation_id)
        REFERENCES ledger(ledger_archive_id,ledger_id) ON DELETE CASCADE,
    CONSTRAINT review_operation_uk UNIQUE(review_archive_id,review_operation_id)
) STRICT;
CREATE INDEX IF NOT EXISTS review_scope_idx ON review(review_archive_id,review_sequence);
CREATE TRIGGER IF NOT EXISTS review_open AFTER UPDATE OF ledger_conflict ON ledger
    WHEN new.ledger_conflict=1 AND old.ledger_conflict=0 BEGIN
    INSERT INTO review VALUES(new.ledger_sequence,new.ledger_archive_id,new.ledger_id);
END;
CREATE TRIGGER IF NOT EXISTS review_close AFTER UPDATE OF ledger_conflict ON ledger
    WHEN new.ledger_conflict=0 AND old.ledger_conflict=1 BEGIN
    DELETE FROM review WHERE review_sequence=new.ledger_sequence;
END;
INSERT OR IGNORE INTO review SELECT ledger_sequence,ledger_archive_id,ledger_id FROM ledger WHERE ledger_conflict=1;
INSERT INTO store_meta VALUES('vault_revision','3') ON CONFLICT(store_meta_key) DO UPDATE SET store_meta_value='3';
