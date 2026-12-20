-- The service and Git maintain independent receipts for each immutable sealed operation.
CREATE TABLE destination (
    destination_archive_id BLOB NOT NULL REFERENCES archive(archive_id) ON DELETE CASCADE,
    destination_kind TEXT NOT NULL CHECK(destination_kind IN ('service','git')),
    destination_uri TEXT NOT NULL CHECK(length(destination_uri) BETWEEN 1 AND 4096),
    destination_generation BLOB,
    destination_position INTEGER NOT NULL DEFAULT 0 CHECK(destination_position>=0),
    destination_last_ms INTEGER,
    destination_failure TEXT,
    destination_pending INTEGER NOT NULL DEFAULT 0 CHECK(destination_pending>=0),
    destination_strict INTEGER NOT NULL CHECK(destination_strict IN (0,1)),
    CONSTRAINT destination_pk PRIMARY KEY(destination_archive_id,destination_kind)
) STRICT, WITHOUT ROWID;

CREATE TABLE credential (
    credential_origin TEXT NOT NULL CONSTRAINT credential_pk PRIMARY KEY,
    credential_account_id BLOB NOT NULL CHECK(length(credential_account_id)=16),
    credential_secret BLOB NOT NULL CHECK(length(credential_secret) BETWEEN 1 AND 65536),
    credential_expires_ms INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

CREATE TABLE sealed (
    sealed_archive_id BLOB NOT NULL,
    sealed_operation BLOB NOT NULL,
    sealed_epoch INTEGER NOT NULL,
    sealed_data BLOB NOT NULL CHECK(length(sealed_data) BETWEEN 1 AND 2097152),
    CONSTRAINT sealed_pk PRIMARY KEY(sealed_archive_id,sealed_operation),
    CONSTRAINT sealed_operation_fk FOREIGN KEY(sealed_archive_id,sealed_operation)
        REFERENCES ledger(ledger_archive_id,ledger_id),
    CONSTRAINT sealed_epoch_fk FOREIGN KEY(sealed_archive_id,sealed_epoch)
        REFERENCES archive_key(archive_key_archive_id,archive_key_epoch)
) STRICT, WITHOUT ROWID;
CREATE INDEX sealed_epoch_idx ON sealed(sealed_archive_id,sealed_epoch);

CREATE TABLE outbox (
    outbox_archive_id BLOB NOT NULL,
    outbox_kind TEXT NOT NULL,
    outbox_operation BLOB NOT NULL,
    outbox_priority INTEGER NOT NULL CHECK(outbox_priority IN (0,1)),
    outbox_sequence INTEGER NOT NULL,
    outbox_attempt_ms INTEGER NOT NULL,
    CONSTRAINT outbox_pk PRIMARY KEY(outbox_archive_id,outbox_kind,outbox_operation),
    CONSTRAINT outbox_destination_fk FOREIGN KEY(outbox_archive_id,outbox_kind)
        REFERENCES destination(destination_archive_id,destination_kind) ON DELETE CASCADE,
    CONSTRAINT outbox_ledger_fk FOREIGN KEY(outbox_archive_id,outbox_operation)
        REFERENCES ledger(ledger_archive_id,ledger_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX outbox_pending_idx ON outbox(outbox_archive_id,outbox_kind,outbox_attempt_ms,outbox_priority DESC,outbox_sequence);
CREATE INDEX outbox_ledger_idx ON outbox(outbox_archive_id,outbox_operation);

CREATE TABLE receipt (
    receipt_archive_id BLOB NOT NULL,
    receipt_kind TEXT NOT NULL,
    receipt_operation BLOB NOT NULL,
    receipt_position INTEGER,
    receipt_accepted_ms INTEGER NOT NULL,
    CONSTRAINT receipt_pk PRIMARY KEY(receipt_archive_id,receipt_kind,receipt_operation),
    CONSTRAINT receipt_destination_fk FOREIGN KEY(receipt_archive_id,receipt_kind)
        REFERENCES destination(destination_archive_id,destination_kind) ON DELETE CASCADE,
    CONSTRAINT receipt_operation_fk FOREIGN KEY(receipt_archive_id,receipt_operation)
        REFERENCES ledger(ledger_archive_id,ledger_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX receipt_operation_idx ON receipt(receipt_archive_id,receipt_operation);
CREATE UNIQUE INDEX receipt_position_idx ON receipt(receipt_archive_id,receipt_kind,receipt_position)
    WHERE receipt_position IS NOT NULL;
