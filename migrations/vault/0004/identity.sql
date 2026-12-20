-- The Work archive also owns the unchanged 1.x tables. Private key columns never leave SQLCipher.
CREATE TABLE profile (
    profile_id BLOB NOT NULL CONSTRAINT profile_pk PRIMARY KEY CHECK(length(profile_id)=16),
    profile_account_id BLOB NOT NULL CHECK(length(profile_account_id)=16),
    profile_device_id BLOB NOT NULL CHECK(length(profile_device_id)=16),
    profile_signer BLOB NOT NULL CHECK(length(profile_signer)=32),
    profile_checkpoint_signer BLOB NOT NULL CHECK(length(profile_checkpoint_signer)=32),
    profile_receiver TEXT NOT NULL,
    profile_generation INTEGER NOT NULL DEFAULT 0 CHECK(profile_generation>=0),
    profile_legacy_config BLOB,
    profile_legacy_state BLOB,
    profile_legacy_count INTEGER NOT NULL CHECK(profile_legacy_count>=0)
) STRICT, WITHOUT ROWID;

CREATE TABLE archive (
    archive_id BLOB NOT NULL CONSTRAINT archive_pk PRIMARY KEY CHECK(length(archive_id)=16),
    archive_name TEXT NOT NULL CHECK(length(archive_name) BETWEEN 1 AND 96),
    archive_kind TEXT NOT NULL CHECK(archive_kind IN ('work','personal','private','shared')),
    archive_stream_id BLOB NOT NULL CONSTRAINT archive_stream_uk UNIQUE CHECK(length(archive_stream_id)=16),
    archive_epoch INTEGER NOT NULL CHECK(archive_epoch>0),
    archive_generation INTEGER NOT NULL DEFAULT 0 CHECK(archive_generation>=0),
    archive_partial INTEGER NOT NULL DEFAULT 0 CHECK(archive_partial IN (0,1)),
    archive_checkpoint BLOB NOT NULL CHECK(length(archive_checkpoint)=32)
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX archive_default_idx ON archive(archive_kind) WHERE archive_kind IN ('work','personal');
CREATE INDEX archive_name_idx ON archive(archive_name,archive_id);

CREATE TABLE archive_key (
    archive_key_archive_id BLOB NOT NULL REFERENCES archive(archive_id) ON DELETE CASCADE,
    archive_key_epoch INTEGER NOT NULL CHECK(archive_key_epoch>0),
    archive_key_secret BLOB NOT NULL CHECK(length(archive_key_secret)=32),
    CONSTRAINT archive_key_pk PRIMARY KEY(archive_key_archive_id,archive_key_epoch)
) STRICT, WITHOUT ROWID;

CREATE TABLE member (
    member_archive_id BLOB NOT NULL,
    member_epoch INTEGER NOT NULL,
    member_account_id BLOB NOT NULL CHECK(length(member_account_id)=16),
    member_eligible_ms INTEGER NOT NULL,
    member_role TEXT NOT NULL CHECK(member_role IN ('owner','editor','participant','viewer')),
    CONSTRAINT member_pk PRIMARY KEY(member_archive_id,member_epoch,member_account_id),
    CONSTRAINT member_epoch_fk FOREIGN KEY(member_archive_id,member_epoch)
        REFERENCES archive_key(archive_key_archive_id,archive_key_epoch) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX member_account_idx ON member(member_account_id,member_archive_id);

CREATE TABLE signer (
    signer_archive_id BLOB NOT NULL,
    signer_epoch INTEGER NOT NULL,
    signer_device_id BLOB NOT NULL CHECK(length(signer_device_id)=16),
    signer_account_id BLOB NOT NULL,
    signer_public BLOB NOT NULL CHECK(length(signer_public) BETWEEN 1 AND 16384),
    CONSTRAINT signer_pk PRIMARY KEY(signer_archive_id,signer_epoch,signer_device_id),
    CONSTRAINT signer_member_fk FOREIGN KEY(signer_archive_id,signer_epoch,signer_account_id)
        REFERENCES member(member_archive_id,member_epoch,member_account_id) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX signer_account_idx ON signer(signer_archive_id,signer_epoch,signer_account_id);
CREATE INDEX signer_device_idx ON signer(signer_device_id,signer_epoch);

-- Immutable v2 events retain their wire bytes. A private v1 event refers to its one canonical source.
CREATE TABLE ledger (
    ledger_sequence INTEGER NOT NULL CONSTRAINT ledger_pk PRIMARY KEY,
    ledger_archive_id BLOB NOT NULL REFERENCES archive(archive_id),
    ledger_id BLOB NOT NULL CHECK(length(ledger_id)=16),
    ledger_item_id BLOB CHECK(ledger_item_id IS NULL OR length(ledger_item_id)=16),
    ledger_author_id BLOB NOT NULL CHECK(length(ledger_author_id)=16),
    ledger_recorded_ms INTEGER NOT NULL,
    ledger_activity_ms INTEGER NOT NULL,
    ledger_label TEXT NOT NULL CHECK(length(ledger_label) BETWEEN 1 AND 96),
    ledger_body BLOB CHECK(length(ledger_body) BETWEEN 1 AND 2097152),
    ledger_legacy_id BLOB REFERENCES event(event_id),
    ledger_priority INTEGER NOT NULL CHECK(ledger_priority IN (0,1)),
    ledger_local INTEGER NOT NULL CHECK(ledger_local IN (0,1)),
    ledger_conflict INTEGER NOT NULL DEFAULT 0 CHECK(ledger_conflict IN (0,1)),
    CONSTRAINT ledger_body_one CHECK((ledger_body IS NULL)<>(ledger_legacy_id IS NULL)),
    CONSTRAINT ledger_id_uk UNIQUE(ledger_archive_id,ledger_id)
) STRICT;
CREATE INDEX ledger_item_idx ON ledger(ledger_archive_id,ledger_item_id,ledger_recorded_ms,ledger_id);
CREATE INDEX ledger_time_idx ON ledger(ledger_archive_id,ledger_recorded_ms,ledger_id);
CREATE INDEX ledger_legacy_idx ON ledger(ledger_legacy_id) WHERE ledger_legacy_id IS NOT NULL;
CREATE INDEX ledger_author_idx ON ledger(ledger_author_id,ledger_sequence);
CREATE INDEX ledger_conflict_idx ON ledger(ledger_archive_id,ledger_id) WHERE ledger_conflict=1;
CREATE INDEX ledger_queue_idx ON ledger(ledger_archive_id,ledger_local,ledger_priority DESC,ledger_sequence);

CREATE TABLE journal (
    journal_generation INTEGER NOT NULL CONSTRAINT journal_pk PRIMARY KEY,
    journal_archive_id BLOB NOT NULL REFERENCES archive(archive_id),
    journal_item_id BLOB,
    journal_when_ms INTEGER NOT NULL
) STRICT;
CREATE INDEX journal_archive_idx ON journal(journal_archive_id,journal_generation);
CREATE INDEX journal_item_idx ON journal(journal_archive_id,journal_item_id);
