-- Explicit causal edges let one incoming edit compare against a whole branch.
CREATE TABLE IF NOT EXISTS lineage (
    lineage_archive_id BLOB NOT NULL,
    lineage_version_id BLOB NOT NULL,
    lineage_subject_id BLOB NOT NULL CHECK(length(lineage_subject_id)=16),
    lineage_kind TEXT NOT NULL CHECK(lineage_kind IN ('item','category','view','reminder','schedule')),
    lineage_parent_id BLOB CHECK(lineage_parent_id IS NULL OR length(lineage_parent_id)=16),
    lineage_enabled INTEGER NOT NULL CHECK(lineage_enabled IN (0,1)),
    lineage_leaf INTEGER NOT NULL CHECK(lineage_leaf IN (0,1)),
    CONSTRAINT lineage_pk PRIMARY KEY(lineage_archive_id,lineage_version_id),
    CONSTRAINT lineage_version_fk FOREIGN KEY(lineage_archive_id,lineage_version_id)
        REFERENCES ledger(ledger_archive_id,ledger_id) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS lineage_subject_idx ON lineage(lineage_archive_id,lineage_subject_id,lineage_kind,lineage_version_id);
CREATE INDEX IF NOT EXISTS lineage_parent_idx ON lineage(lineage_archive_id,lineage_parent_id,lineage_kind,lineage_subject_id);
CREATE INDEX IF NOT EXISTS lineage_leaf_idx ON lineage(lineage_archive_id,lineage_subject_id,lineage_kind,lineage_enabled,lineage_version_id DESC) WHERE lineage_leaf=1;

-- One reminder edit can observe concurrent changes on more than one device.
CREATE TABLE IF NOT EXISTS observation (
    observation_archive_id BLOB NOT NULL,
    observation_item_id BLOB NOT NULL CHECK(length(observation_item_id)=16),
    observation_version_id BLOB NOT NULL,
    observation_parent_id BLOB NOT NULL CHECK(length(observation_parent_id)=16),
    CONSTRAINT observation_pk PRIMARY KEY(observation_archive_id,observation_version_id,observation_parent_id),
    CONSTRAINT observation_version_fk FOREIGN KEY(observation_archive_id,observation_version_id)
        REFERENCES lineage(lineage_archive_id,lineage_version_id) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS observation_parent_idx ON observation(observation_archive_id,observation_item_id,observation_parent_id);

INSERT INTO store_meta VALUES('vault_revision','2') ON CONFLICT(store_meta_key) DO UPDATE SET store_meta_value='2';
