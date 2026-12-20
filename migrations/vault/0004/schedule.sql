-- Revision evidence lives in the canonical event, indexed by effective boundary.
CREATE TABLE schedule (
    schedule_archive_id BLOB NOT NULL,
    schedule_item_id BLOB NOT NULL,
    schedule_revision BLOB NOT NULL,
    schedule_parent BLOB,
    schedule_boundary_ms INTEGER NOT NULL,
    schedule_enabled INTEGER NOT NULL CHECK(schedule_enabled IN (0,1)),
    schedule_current INTEGER NOT NULL CHECK(schedule_current IN (0,1)),
    schedule_active INTEGER NOT NULL CHECK(schedule_active IN (0,1)),
    schedule_zone TEXT,
    schedule_assignee BLOB,
    schedule_frequency TEXT,
    CONSTRAINT schedule_pk PRIMARY KEY(schedule_archive_id,schedule_revision),
    CONSTRAINT schedule_item_fk FOREIGN KEY(schedule_archive_id,schedule_item_id)
        REFERENCES item(item_archive_id,item_id) ON DELETE CASCADE,
    CONSTRAINT schedule_revision_fk FOREIGN KEY(schedule_archive_id,schedule_revision)
        REFERENCES ledger(ledger_archive_id,ledger_id)
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX schedule_one_idx ON schedule(schedule_archive_id,schedule_item_id) WHERE schedule_current=1;
CREATE INDEX schedule_timeline_idx ON schedule(schedule_archive_id,schedule_item_id,schedule_boundary_ms,schedule_revision);
CREATE INDEX schedule_parent_idx ON schedule(schedule_archive_id,schedule_parent);
CREATE INDEX schedule_member_idx ON schedule(schedule_archive_id,schedule_assignee);
CREATE INDEX schedule_frequency_idx ON schedule(schedule_archive_id,schedule_frequency,schedule_item_id);
CREATE INDEX schedule_active_idx ON schedule(schedule_active,schedule_archive_id,schedule_item_id);

CREATE TABLE preference (
    preference_archive_id BLOB NOT NULL,
    preference_item_id BLOB NOT NULL,
    preference_version BLOB NOT NULL,
    preference_enabled INTEGER NOT NULL CHECK(preference_enabled IN (0,1)),
    CONSTRAINT preference_pk PRIMARY KEY(preference_archive_id,preference_item_id),
    CONSTRAINT preference_item_fk FOREIGN KEY(preference_archive_id,preference_item_id)
        REFERENCES item(item_archive_id,item_id) ON DELETE CASCADE,
    CONSTRAINT preference_version_fk FOREIGN KEY(preference_archive_id,preference_version)
        REFERENCES ledger(ledger_archive_id,ledger_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX preference_version_idx ON preference(preference_archive_id,preference_version);

CREATE TABLE muted (
    muted_archive_id BLOB NOT NULL,
    muted_item_id BLOB NOT NULL,
    CONSTRAINT muted_pk PRIMARY KEY(muted_archive_id,muted_item_id),
    CONSTRAINT muted_item_fk FOREIGN KEY(muted_archive_id,muted_item_id)
        REFERENCES item(item_archive_id,item_id) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

CREATE TABLE outcome (
    outcome_archive_id BLOB NOT NULL,
    outcome_revision BLOB NOT NULL,
    outcome_id BLOB NOT NULL,
    outcome_slot BLOB NOT NULL CHECK(length(outcome_slot) BETWEEN 1 AND 512),
    outcome_member BLOB NOT NULL CHECK(length(outcome_member)=16),
    outcome_amount INTEGER NOT NULL DEFAULT 0 CHECK(outcome_amount>=0),
    outcome_depth INTEGER NOT NULL DEFAULT 0 CHECK(outcome_depth>=0),
    outcome_due_ms INTEGER NOT NULL,
    outcome_actual_ms INTEGER NOT NULL,
    outcome_winner INTEGER NOT NULL DEFAULT 0 CHECK(outcome_winner IN (0,1)),
    outcome_closed INTEGER NOT NULL CHECK(outcome_closed IN (0,1)),
    outcome_snoozed_ms INTEGER,
    CONSTRAINT outcome_pk PRIMARY KEY(outcome_archive_id,outcome_id),
    CONSTRAINT outcome_revision_fk FOREIGN KEY(outcome_archive_id,outcome_revision)
        REFERENCES schedule(schedule_archive_id,schedule_revision),
    CONSTRAINT outcome_id_fk FOREIGN KEY(outcome_archive_id,outcome_id)
        REFERENCES ledger(ledger_archive_id,ledger_id)
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX outcome_winner_idx ON outcome(outcome_archive_id,outcome_revision,outcome_slot) WHERE outcome_winner=1;
CREATE INDEX outcome_slot_idx ON outcome(outcome_archive_id,outcome_revision,outcome_slot,outcome_id);
CREATE INDEX outcome_due_idx ON outcome(outcome_archive_id,outcome_revision,outcome_due_ms,outcome_id);
CREATE INDEX outcome_target_idx ON outcome(outcome_archive_id,outcome_revision,outcome_member,outcome_due_ms,outcome_amount) WHERE outcome_winner=1;
CREATE INDEX outcome_anchor_idx ON outcome(outcome_archive_id,outcome_revision,outcome_member,outcome_depth) WHERE outcome_winner=1 AND outcome_closed=1;
CREATE INDEX outcome_actual_idx ON outcome(outcome_archive_id,outcome_actual_ms,outcome_id);
CREATE INDEX outcome_snoozed_idx ON outcome(outcome_archive_id,outcome_revision,outcome_snoozed_ms) WHERE outcome_snoozed_ms IS NOT NULL;

-- A device owns exactly one next deadline per item. Expiring random handles never contain task data.
CREATE TABLE deadline (
    deadline_archive_id BLOB NOT NULL,
    deadline_item_id BLOB NOT NULL,
    deadline_revision BLOB NOT NULL,
    deadline_due_ms INTEGER NOT NULL,
    deadline_fire_ms INTEGER NOT NULL,
    deadline_slot BLOB NOT NULL CHECK(length(deadline_slot) BETWEEN 1 AND 512),
    deadline_tzdb TEXT NOT NULL,
    CONSTRAINT deadline_pk PRIMARY KEY(deadline_archive_id,deadline_item_id),
    CONSTRAINT deadline_item_fk FOREIGN KEY(deadline_archive_id,deadline_item_id)
        REFERENCES item(item_archive_id,item_id) ON DELETE CASCADE,
    CONSTRAINT deadline_revision_fk FOREIGN KEY(deadline_archive_id,deadline_revision)
        REFERENCES schedule(schedule_archive_id,schedule_revision)
) STRICT, WITHOUT ROWID;
CREATE INDEX deadline_fire_idx ON deadline(deadline_fire_ms,deadline_archive_id,deadline_item_id);
CREATE INDEX deadline_revision_idx ON deadline(deadline_archive_id,deadline_revision);
CREATE INDEX deadline_due_idx ON deadline(deadline_due_ms,deadline_item_id);

CREATE TABLE delivery (
    delivery_handle BLOB NOT NULL CONSTRAINT delivery_pk PRIMARY KEY CHECK(length(delivery_handle)=16),
    delivery_archive_id BLOB NOT NULL,
    delivery_item_id BLOB NOT NULL,
    delivery_revision BLOB NOT NULL,
    delivery_slot BLOB NOT NULL CHECK(length(delivery_slot) BETWEEN 1 AND 512),
    delivery_due_ms INTEGER NOT NULL,
    delivery_fire_ms INTEGER NOT NULL,
    delivery_expires_ms INTEGER NOT NULL,
    delivery_state TEXT NOT NULL CHECK(delivery_state IN ('reserved','claimed','submitted','failed','cancel','withdrawn','acted','dismissed')),
    delivery_lease_ms INTEGER,
    delivery_platform_id TEXT,
    delivery_attempts INTEGER NOT NULL CHECK(delivery_attempts BETWEEN 1 AND 10),
    CONSTRAINT delivery_item_fk FOREIGN KEY(delivery_archive_id,delivery_item_id)
        REFERENCES item(item_archive_id,item_id) ON DELETE CASCADE,
    CONSTRAINT delivery_revision_fk FOREIGN KEY(delivery_archive_id,delivery_revision)
        REFERENCES schedule(schedule_archive_id,schedule_revision)
) STRICT, WITHOUT ROWID;
-- A reservation may be cancelled before its fire time, then legitimately enter the horizon again.
CREATE UNIQUE INDEX delivery_slot_uk ON delivery(delivery_archive_id,delivery_item_id,delivery_revision,delivery_slot,delivery_fire_ms)
    WHERE delivery_state NOT IN ('cancel','withdrawn');
CREATE INDEX delivery_item_fire_idx ON delivery(delivery_archive_id,delivery_item_id,delivery_fire_ms);
CREATE INDEX delivery_state_idx ON delivery(delivery_state,delivery_lease_ms);
CREATE INDEX delivery_expiry_idx ON delivery(delivery_expires_ms);
CREATE INDEX delivery_submitted_idx ON delivery(delivery_fire_ms,delivery_handle) WHERE delivery_state='submitted';
CREATE INDEX delivery_live_expiry_idx ON delivery(delivery_expires_ms) WHERE delivery_state IN ('submitted','claimed','failed');
CREATE INDEX delivery_revision_idx ON delivery(delivery_archive_id,delivery_revision);
