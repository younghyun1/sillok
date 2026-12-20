-- Additive relay state. All of these tables reside in the encrypted SQLCipher database.
CREATE TABLE IF NOT EXISTS connection (
    connection_id INTEGER NOT NULL CONSTRAINT connection_pk PRIMARY KEY CHECK(connection_id=1),
    connection_origin TEXT NOT NULL CHECK(length(connection_origin) BETWEEN 1 AND 2048),
    connection_strict INTEGER NOT NULL CHECK(connection_strict IN (0,1)),
    connection_online INTEGER NOT NULL DEFAULT 0 CHECK(connection_online IN (0,1)),
    connection_bound INTEGER NOT NULL DEFAULT 0 CHECK(connection_bound IN (0,1)),
    connection_quic INTEGER NOT NULL DEFAULT 0 CHECK(connection_quic IN (0,1)),
    connection_active_quic INTEGER NOT NULL DEFAULT 0 CHECK(connection_active_quic IN (0,1)),
    connection_error TEXT
) STRICT;

CREATE TABLE IF NOT EXISTS membership (
    membership_archive_id BLOB NOT NULL,
    membership_epoch INTEGER NOT NULL,
    membership_position INTEGER NOT NULL CHECK(membership_position>=0),
    membership_roster BLOB NOT NULL CHECK(length(membership_roster) BETWEEN 1 AND 1048576),
    membership_pin BLOB NOT NULL CHECK(length(membership_pin)=32),
    CONSTRAINT membership_pk PRIMARY KEY(membership_archive_id,membership_epoch),
    CONSTRAINT membership_key_fk FOREIGN KEY(membership_archive_id,membership_epoch)
        REFERENCES archive_key(archive_key_archive_id,archive_key_epoch) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS artifact (
    artifact_hash BLOB NOT NULL CONSTRAINT artifact_pk PRIMARY KEY CHECK(length(artifact_hash)=32),
    artifact_proof BLOB NOT NULL CHECK(length(artifact_proof) BETWEEN 1 AND 65536)
) STRICT, WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS witness (
    witness_archive_id BLOB NOT NULL,
    witness_operation_id BLOB NOT NULL,
    witness_hash BLOB NOT NULL REFERENCES artifact(artifact_hash),
    CONSTRAINT witness_pk PRIMARY KEY(witness_archive_id,witness_operation_id),
    CONSTRAINT witness_sealed_fk FOREIGN KEY(witness_archive_id,witness_operation_id)
        REFERENCES sealed(sealed_archive_id,sealed_operation) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS witness_hash_idx ON witness(witness_hash);

CREATE TABLE IF NOT EXISTS invitation (
    invitation_stream_id BLOB NOT NULL CONSTRAINT invitation_pk PRIMARY KEY CHECK(length(invitation_stream_id)=16),
    invitation_id BLOB NOT NULL CONSTRAINT invitation_uk UNIQUE CHECK(length(invitation_id)=16),
    invitation_head BLOB NOT NULL CHECK(length(invitation_head)<=2048),
    invitation_offer BLOB NOT NULL CHECK(length(invitation_offer)<=32768),
    invitation_expires_ms INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS invitation_expires_idx ON invitation(invitation_expires_ms);

CREATE TABLE IF NOT EXISTS exchange (
    exchange_archive_id BLOB NOT NULL CONSTRAINT exchange_pk PRIMARY KEY REFERENCES archive(archive_id) ON DELETE CASCADE,
    exchange_applied INTEGER NOT NULL DEFAULT 0 CHECK(exchange_applied>=0),
    exchange_peers INTEGER NOT NULL DEFAULT 0 CHECK(exchange_peers>=0),
    exchange_acknowledged INTEGER NOT NULL DEFAULT 0 CHECK(exchange_acknowledged>=0)
) STRICT, WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS transition (
    transition_id BLOB NOT NULL CONSTRAINT transition_pk PRIMARY KEY CHECK(length(transition_id)=16),
    transition_parent_id BLOB NOT NULL REFERENCES archive(archive_id),
    transition_pin BLOB NOT NULL CHECK(length(transition_pin)=32),
    transition_secret BLOB NOT NULL CHECK(length(transition_secret)=32),
    transition_name TEXT NOT NULL CHECK(length(transition_name) BETWEEN 1 AND 96),
    transition_created_ms INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS transition_parent_idx ON transition(transition_parent_id);
CREATE INDEX IF NOT EXISTS transition_created_idx ON transition(transition_created_ms);

CREATE TABLE IF NOT EXISTS isolated (
    isolated_archive_id BLOB NOT NULL,
    isolated_operation_id BLOB NOT NULL,
    isolated_reason TEXT NOT NULL,
    isolated_at_ms INTEGER NOT NULL,
    CONSTRAINT isolated_pk PRIMARY KEY(isolated_archive_id,isolated_operation_id),
    CONSTRAINT isolated_ledger_fk FOREIGN KEY(isolated_archive_id,isolated_operation_id)
        REFERENCES ledger(ledger_archive_id,ledger_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS isolated_at_idx ON isolated(isolated_at_ms);

CREATE TABLE IF NOT EXISTS mirror_head (
    mirror_head_archive_id BLOB NOT NULL CONSTRAINT mirror_head_pk PRIMARY KEY REFERENCES archive(archive_id),
    mirror_head_commit TEXT NOT NULL CHECK(length(mirror_head_commit) BETWEEN 40 AND 64),
    mirror_head_name TEXT NOT NULL CHECK(length(mirror_head_name) BETWEEN 1 AND 256)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS outbox_sequence_idx ON outbox(outbox_archive_id,outbox_kind,outbox_sequence);
CREATE INDEX IF NOT EXISTS outbox_urgent_idx ON outbox(outbox_priority DESC,outbox_kind,outbox_sequence);
CREATE TABLE IF NOT EXISTS withdrawn (
    withdrawn_archive_id BLOB NOT NULL CONSTRAINT withdrawn_pk PRIMARY KEY REFERENCES archive(archive_id),
    withdrawn_at_ms INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS baseline_anchor (
    baseline_anchor_archive_id BLOB NOT NULL REFERENCES archive(archive_id) ON DELETE CASCADE,
    baseline_anchor_revision BLOB NOT NULL CHECK(length(baseline_anchor_revision)=16),
    baseline_anchor_action BLOB NOT NULL CHECK(length(baseline_anchor_action)=16),
    baseline_anchor_body BLOB NOT NULL CHECK(length(baseline_anchor_body)<=512),
    CONSTRAINT baseline_anchor_pk PRIMARY KEY(baseline_anchor_archive_id,baseline_anchor_revision)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS baseline_anchor_action_idx ON baseline_anchor(baseline_anchor_archive_id,baseline_anchor_action);

CREATE TABLE IF NOT EXISTS forwarding (
    forwarding_archive_id BLOB NOT NULL REFERENCES archive(archive_id) ON DELETE CASCADE,
    forwarding_position INTEGER NOT NULL CHECK(forwarding_position>0),
    forwarding_epoch INTEGER NOT NULL CHECK(forwarding_epoch>0),
    forwarding_upload BLOB NOT NULL CHECK(length(forwarding_upload) BETWEEN 1 AND 2097152),
    CONSTRAINT forwarding_pk PRIMARY KEY(forwarding_archive_id,forwarding_epoch,forwarding_position)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS forwarding_position_idx ON forwarding(forwarding_archive_id,forwarding_position);
-- A current-only participant needs the remaining collective goal without the archived check-in history.
CREATE TABLE IF NOT EXISTS progress (
    progress_archive_id BLOB NOT NULL REFERENCES archive(archive_id) ON DELETE CASCADE,
    progress_revision BLOB NOT NULL CHECK(length(progress_revision)=16),
    progress_start_ms INTEGER NOT NULL,
    progress_amount INTEGER NOT NULL CHECK(progress_amount BETWEEN 1 AND 1000000000000),
    CONSTRAINT progress_pk PRIMARY KEY(progress_archive_id,progress_revision)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS progress_start_idx ON progress(progress_archive_id,progress_start_ms);
-- Bounded by the number of current personal rules. A dismissed suggestion is device-local.
CREATE TABLE IF NOT EXISTS travel (
    travel_archive_id BLOB NOT NULL,
    travel_item_id BLOB NOT NULL,
    travel_device_id BLOB NOT NULL CHECK(length(travel_device_id)=16),
    travel_keep TEXT CHECK(length(travel_keep) BETWEEN 1 AND 128),
    CONSTRAINT travel_pk PRIMARY KEY(travel_archive_id,travel_item_id),
    CONSTRAINT travel_fk1 FOREIGN KEY(travel_archive_id,travel_item_id) REFERENCES item(item_archive_id,item_id) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS travel_device_idx ON travel(travel_device_id,travel_archive_id,travel_item_id);
CREATE INDEX IF NOT EXISTS travel_item_idx ON travel(travel_item_id);
