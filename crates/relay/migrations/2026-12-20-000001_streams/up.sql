-- PostgreSQL 18 and later. Migration and runtime roles must be different.
CREATE TYPE member_role_kind AS ENUM ('viewer','participant','editor','owner');

CREATE TABLE account (
    account_id uuid NOT NULL DEFAULT uuidv7(),
    account_subject bytea NOT NULL,
    account_admin boolean NOT NULL DEFAULT false,
    account_enabled boolean NOT NULL DEFAULT true,
    account_quota bigint NOT NULL DEFAULT 1073741824,
    account_used bigint NOT NULL DEFAULT 0,
    account_created timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT account_pk PRIMARY KEY (account_id),
    CONSTRAINT account_uk1 UNIQUE (account_subject),
    CONSTRAINT account_ck1 CHECK (octet_length(account_subject)=32 AND account_quota BETWEEN 1048576 AND 1099511627776),
    CONSTRAINT account_ck2 CHECK (account_used BETWEEN 0 AND account_quota)
);
CREATE INDEX account_created_idx ON account (account_created);

CREATE TABLE device (
    device_id uuid NOT NULL DEFAULT uuidv7(),
    device_account_id uuid NOT NULL,
    device_identity bytea NOT NULL,
    device_enabled boolean NOT NULL DEFAULT true,
    device_created timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT device_pk PRIMARY KEY (device_id),
    CONSTRAINT device_fk1 FOREIGN KEY (device_account_id) REFERENCES account(account_id),
    CONSTRAINT device_uk1 UNIQUE (device_id, device_account_id),
    CONSTRAINT device_ck1 CHECK (octet_length(device_identity) BETWEEN 1 AND 16384)
);
CREATE INDEX device_account_id_created_idx ON device (device_account_id, device_created);
CREATE INDEX device_created_idx ON device (device_created);

CREATE TABLE enrollment (
    enrollment_id uuid NOT NULL DEFAULT uuidv7(),
    enrollment_digest bytea NOT NULL,
    enrollment_admin boolean NOT NULL DEFAULT false,
    enrollment_subject bytea,
    enrollment_expires timestamptz NOT NULL,
    enrollment_used timestamptz,
    enrollment_created timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT enrollment_pk PRIMARY KEY (enrollment_id),
    CONSTRAINT enrollment_uk1 UNIQUE (enrollment_digest),
    CONSTRAINT enrollment_ck1 CHECK (octet_length(enrollment_digest)=32 AND (enrollment_subject IS NULL OR octet_length(enrollment_subject)=32))
);
CREATE INDEX enrollment_expires_idx ON enrollment (enrollment_expires);
CREATE INDEX enrollment_used_idx ON enrollment (enrollment_used);
CREATE INDEX enrollment_subject_idx ON enrollment (enrollment_subject);
CREATE INDEX enrollment_created_idx ON enrollment (enrollment_created);

CREATE TABLE challenge (
    challenge_id uuid NOT NULL DEFAULT uuidv7(),
    challenge_state bytea NOT NULL,
    challenge_method text NOT NULL,
    challenge_port integer NOT NULL,
    challenge_pkce text NOT NULL,
    challenge_expires timestamptz NOT NULL,
    CONSTRAINT challenge_pk PRIMARY KEY (challenge_id),
    CONSTRAINT challenge_uk1 UNIQUE (challenge_state),
    CONSTRAINT challenge_ck1 CHECK (octet_length(challenge_state)=32 AND length(challenge_pkce)=43),
    CONSTRAINT challenge_ck2 CHECK ((challenge_method='desktop' AND challenge_port BETWEEN 1024 AND 65535) OR (challenge_method IN ('web','mobile') AND challenge_port=0))
);
CREATE INDEX challenge_expires_idx ON challenge (challenge_expires);

CREATE TABLE login (
    login_id uuid NOT NULL DEFAULT uuidv7(),
    login_device_id uuid NOT NULL,
    login_access bytea NOT NULL,
    login_expires timestamptz NOT NULL,
    login_strong timestamptz NOT NULL,
    login_end timestamptz NOT NULL,
    login_revoked timestamptz,
    CONSTRAINT login_pk PRIMARY KEY (login_id),
    CONSTRAINT login_fk1 FOREIGN KEY (login_device_id) REFERENCES device(device_id),
    CONSTRAINT login_uk1 UNIQUE (login_access),
    CONSTRAINT login_ck1 CHECK (octet_length(login_access)=32 AND login_strong<login_end AND login_expires<=login_end)
);
CREATE INDEX login_device_id_expires_idx ON login (login_device_id, login_expires);
CREATE INDEX login_expires_idx ON login (login_expires);
CREATE INDEX login_strong_idx ON login (login_strong);
CREATE INDEX login_end_idx ON login (login_end);
CREATE INDEX login_revoked_idx ON login (login_revoked);

CREATE TABLE renewal (
    renewal_id uuid NOT NULL DEFAULT uuidv7(),
    renewal_login_id uuid NOT NULL,
    renewal_digest bytea NOT NULL,
    renewal_used timestamptz,
    renewal_created timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT renewal_pk PRIMARY KEY (renewal_id),
    CONSTRAINT renewal_fk1 FOREIGN KEY (renewal_login_id) REFERENCES login(login_id) ON DELETE CASCADE,
    CONSTRAINT renewal_uk1 UNIQUE (renewal_digest),
    CONSTRAINT renewal_ck1 CHECK (octet_length(renewal_digest)=32)
);
CREATE INDEX renewal_login_id_created_idx ON renewal (renewal_login_id, renewal_created);
CREATE INDEX renewal_created_idx ON renewal (renewal_created);
CREATE INDEX renewal_used_idx ON renewal (renewal_used);

CREATE TABLE stream (
    stream_id uuid NOT NULL DEFAULT uuidv7(),
    stream_archive_id uuid NOT NULL,
    stream_epoch bigint NOT NULL,
    stream_generation uuid NOT NULL DEFAULT uuidv7(),
    stream_position bigint NOT NULL DEFAULT 0,
    stream_pin bytea NOT NULL,
    stream_creator_id uuid NOT NULL,
    stream_members integer NOT NULL DEFAULT 1,
    stream_bytes bigint NOT NULL DEFAULT 0,
    stream_updated timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT stream_pk PRIMARY KEY (stream_id),
    CONSTRAINT stream_uk1 UNIQUE (stream_archive_id),
    CONSTRAINT stream_fk1 FOREIGN KEY (stream_creator_id) REFERENCES account(account_id),
    CONSTRAINT stream_ck1 CHECK (stream_members BETWEEN 0 AND 48 AND stream_epoch>0 AND stream_position>=0 AND stream_bytes>=0 AND octet_length(stream_pin)=32)
);
CREATE INDEX stream_creator_id_updated_idx ON stream (stream_creator_id, stream_updated);
CREATE INDEX stream_generation_idx ON stream (stream_generation);
CREATE INDEX stream_updated_idx ON stream (stream_updated);

CREATE TABLE member (
    member_stream_id uuid NOT NULL,
    member_device_id uuid NOT NULL,
    member_account_id uuid NOT NULL,
    member_role member_role_kind NOT NULL,
    member_joined bigint NOT NULL,
    member_since bigint NOT NULL,
    member_after bigint NOT NULL,
    member_accepted boolean NOT NULL DEFAULT false,
    CONSTRAINT member_pk PRIMARY KEY (member_stream_id, member_device_id),
    CONSTRAINT member_fk1 FOREIGN KEY (member_stream_id) REFERENCES stream(stream_id),
    CONSTRAINT member_fk2 FOREIGN KEY (member_device_id, member_account_id) REFERENCES device(device_id, device_account_id),
    CONSTRAINT member_ck1 CHECK (member_joined>=member_since AND member_since>=1 AND member_after>=0)
);
CREATE INDEX member_account_id_stream_id_idx ON member (member_account_id, member_stream_id);
CREATE INDEX member_device_id_stream_id_idx ON member (member_device_id, member_stream_id);

CREATE TABLE roster (
    roster_stream_id uuid NOT NULL,
    roster_epoch bigint NOT NULL,
    roster_owner_id uuid NOT NULL,
    roster_body bytea NOT NULL,
    roster_snapshot bytea,
    roster_created timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT roster_pk PRIMARY KEY (roster_stream_id, roster_epoch),
    CONSTRAINT roster_fk1 FOREIGN KEY (roster_stream_id) REFERENCES stream(stream_id),
    CONSTRAINT roster_fk2 FOREIGN KEY (roster_owner_id) REFERENCES device(device_id),
    CONSTRAINT roster_ck1 CHECK (roster_epoch>0 AND octet_length(roster_body) BETWEEN 1 AND 1048576 AND (roster_snapshot IS NULL OR octet_length(roster_snapshot)<=16777216))
);
CREATE INDEX roster_owner_id_idx ON roster (roster_owner_id);
CREATE INDEX roster_created_idx ON roster (roster_created);

CREATE TABLE parcel (
    parcel_id uuid NOT NULL DEFAULT uuidv7(),
    parcel_stream_id uuid NOT NULL,
    parcel_epoch bigint NOT NULL,
    parcel_device_id uuid NOT NULL,
    parcel_invitation_id uuid NOT NULL,
    parcel_expires timestamptz NOT NULL,
    parcel_body bytea NOT NULL,
    parcel_accepted timestamptz,
    CONSTRAINT parcel_pk PRIMARY KEY (parcel_id),
    CONSTRAINT parcel_fk1 FOREIGN KEY (parcel_stream_id, parcel_epoch) REFERENCES roster(roster_stream_id, roster_epoch),
    CONSTRAINT parcel_fk2 FOREIGN KEY (parcel_device_id) REFERENCES device(device_id),
    CONSTRAINT parcel_uk1 UNIQUE (parcel_stream_id, parcel_epoch, parcel_device_id),
    CONSTRAINT parcel_uk2 UNIQUE (parcel_invitation_id),
    CONSTRAINT parcel_ck1 CHECK (octet_length(parcel_body) BETWEEN 1 AND 65536)
);
CREATE INDEX parcel_device_id_expires_idx ON parcel (parcel_device_id, parcel_expires);
CREATE INDEX parcel_expires_idx ON parcel (parcel_expires);
CREATE INDEX parcel_accepted_idx ON parcel (parcel_accepted);

CREATE TABLE bundle (
    bundle_id uuid NOT NULL DEFAULT uuidv7(),
    bundle_stream_id uuid NOT NULL,
    bundle_device_id uuid NOT NULL,
    bundle_epoch bigint NOT NULL,
    bundle_size integer NOT NULL,
    bundle_proof bytea NOT NULL,
    bundle_created timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT bundle_pk PRIMARY KEY (bundle_id),
    CONSTRAINT bundle_fk1 FOREIGN KEY (bundle_stream_id, bundle_epoch) REFERENCES roster(roster_stream_id, roster_epoch),
    CONSTRAINT bundle_fk2 FOREIGN KEY (bundle_device_id) REFERENCES device(device_id),
    CONSTRAINT bundle_uk1 UNIQUE (bundle_stream_id, bundle_id, bundle_device_id),
    CONSTRAINT bundle_ck1 CHECK (bundle_size=octet_length(bundle_proof) AND bundle_size BETWEEN 1 AND 65536)
);
CREATE INDEX bundle_stream_id_epoch_idx ON bundle (bundle_stream_id, bundle_epoch);
CREATE INDEX bundle_device_id_idx ON bundle (bundle_device_id);
CREATE INDEX bundle_created_idx ON bundle (bundle_created);

CREATE TABLE operation (
    operation_stream_id uuid NOT NULL,
    operation_position bigint NOT NULL,
    operation_device_id uuid NOT NULL,
    operation_event_id uuid NOT NULL,
    operation_bundle_id uuid NOT NULL,
    operation_hash bytea NOT NULL,
    operation_sealed bytea NOT NULL,
    operation_size integer NOT NULL,
    operation_created timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT operation_pk PRIMARY KEY (operation_stream_id, operation_position),
    CONSTRAINT operation_fk1 FOREIGN KEY (operation_stream_id, operation_bundle_id, operation_device_id) REFERENCES bundle(bundle_stream_id, bundle_id, bundle_device_id),
    CONSTRAINT operation_uk1 UNIQUE (operation_stream_id, operation_device_id, operation_event_id),
    CONSTRAINT operation_uk2 UNIQUE (operation_stream_id, operation_event_id),
    CONSTRAINT operation_ck1 CHECK (octet_length(operation_hash)=32 AND operation_position>0 AND operation_size BETWEEN 1 AND 2097152 AND octet_length(operation_sealed)=operation_size)
);
CREATE INDEX operation_bundle_id_idx ON operation (operation_bundle_id);
CREATE INDEX operation_device_id_idx ON operation (operation_device_id);
CREATE INDEX operation_event_id_idx ON operation (operation_event_id);
CREATE INDEX operation_created_idx ON operation (operation_created);

CREATE TABLE ack (
    ack_stream_id uuid NOT NULL,
    ack_device_id uuid NOT NULL,
    ack_position bigint NOT NULL,
    ack_updated timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT ack_pk PRIMARY KEY (ack_stream_id, ack_device_id),
    CONSTRAINT ack_fk1 FOREIGN KEY (ack_stream_id, ack_device_id) REFERENCES member(member_stream_id, member_device_id) ON DELETE CASCADE,
    CONSTRAINT ack_ck1 CHECK (ack_position>=0)
);
CREATE INDEX ack_device_id_idx ON ack (ack_device_id);
CREATE INDEX ack_updated_idx ON ack (ack_updated);

CREATE TABLE audit (
    audit_id uuid NOT NULL DEFAULT uuidv7(),
    audit_actor_id uuid,
    audit_device_id uuid,
    audit_stream_id uuid,
    audit_kind text NOT NULL,
    audit_at timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT audit_pk PRIMARY KEY (audit_id),
    CONSTRAINT audit_fk1 FOREIGN KEY (audit_actor_id) REFERENCES account(account_id),
    CONSTRAINT audit_fk2 FOREIGN KEY (audit_device_id) REFERENCES device(device_id),
    CONSTRAINT audit_fk3 FOREIGN KEY (audit_stream_id) REFERENCES stream(stream_id),
    CONSTRAINT audit_ck1 CHECK (audit_kind IN ('admit','login','logout','reuse','revoke','create','rotate','accept','collision','restore','disable'))
);
CREATE INDEX audit_actor_id_at_idx ON audit (audit_actor_id, audit_at);
CREATE INDEX audit_device_id_at_idx ON audit (audit_device_id, audit_at);
CREATE INDEX audit_stream_id_at_idx ON audit (audit_stream_id, audit_at);
CREATE INDEX audit_at_idx ON audit (audit_at);

CREATE UNIQUE INDEX enrollment_once_idx ON enrollment (enrollment_admin) WHERE enrollment_admin;
CREATE UNIQUE INDEX account_single_admin_idx ON account (account_admin) WHERE account_admin;

-- The application sets transaction-local principal IDs after verifying a short-lived credential.
-- Missing and cleared settings deny access. The manager pin is set only after owner authorization.
ALTER TABLE member ENABLE ROW LEVEL SECURITY;
ALTER TABLE member FORCE ROW LEVEL SECURITY;
ALTER TABLE stream ENABLE ROW LEVEL SECURITY;
ALTER TABLE stream FORCE ROW LEVEL SECURITY;
ALTER TABLE roster ENABLE ROW LEVEL SECURITY;
ALTER TABLE roster FORCE ROW LEVEL SECURITY;
ALTER TABLE parcel ENABLE ROW LEVEL SECURITY;
ALTER TABLE parcel FORCE ROW LEVEL SECURITY;
ALTER TABLE bundle ENABLE ROW LEVEL SECURITY;
ALTER TABLE bundle FORCE ROW LEVEL SECURITY;
ALTER TABLE operation ENABLE ROW LEVEL SECURITY;
ALTER TABLE operation FORCE ROW LEVEL SECURITY;
ALTER TABLE ack ENABLE ROW LEVEL SECURITY;
ALTER TABLE ack FORCE ROW LEVEL SECURITY;

CREATE POLICY member_read ON member FOR SELECT USING ((member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid) OR member_stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid);
-- A forwarding owner may present a batch signed by another still-active device of the same account.
CREATE POLICY member_forward ON member FOR SELECT USING (member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.relay_signer',true),'')::uuid AND member_accepted AND member_role='owner');
CREATE POLICY member_create ON member FOR INSERT WITH CHECK (member_stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid);
CREATE POLICY member_change ON member FOR UPDATE USING (member_stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid OR (member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid)) WITH CHECK (member_stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid OR (member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid));
CREATE POLICY member_remove ON member FOR DELETE USING (member_stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid);
CREATE POLICY stream_create ON stream FOR INSERT WITH CHECK (stream_creator_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid);
CREATE POLICY stream_read ON stream FOR SELECT USING (stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid OR EXISTS (SELECT 1 FROM member WHERE member_stream_id=stream_id AND member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid));
CREATE POLICY stream_advance ON stream FOR UPDATE USING (stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid OR EXISTS (SELECT 1 FROM member WHERE member_stream_id=stream_id AND member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid)) WITH CHECK (stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid OR EXISTS (SELECT 1 FROM member WHERE member_stream_id=stream_id AND member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid));
CREATE POLICY roster_read ON roster FOR SELECT USING (roster_stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid OR EXISTS (SELECT 1 FROM member WHERE member_stream_id=roster_stream_id AND member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND roster_epoch>=member_since));
CREATE POLICY roster_create ON roster FOR INSERT WITH CHECK (roster_stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid);
CREATE POLICY parcel_remove ON parcel FOR DELETE USING (parcel_stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid);
CREATE POLICY parcel_read ON parcel FOR SELECT USING (parcel_stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid OR EXISTS (SELECT 1 FROM member WHERE member_stream_id=parcel_stream_id AND member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND parcel_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND parcel_epoch>=member_joined));
CREATE POLICY parcel_create ON parcel FOR INSERT WITH CHECK (parcel_stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid);
CREATE POLICY parcel_accept ON parcel FOR UPDATE USING (parcel_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND EXISTS (SELECT 1 FROM member WHERE member_stream_id=parcel_stream_id AND member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid)) WITH CHECK (parcel_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND EXISTS (SELECT 1 FROM member WHERE member_stream_id=parcel_stream_id AND member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid));
CREATE POLICY bundle_read ON bundle FOR SELECT USING (bundle_stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid OR EXISTS (SELECT 1 FROM member WHERE member_stream_id=bundle_stream_id AND member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND member_accepted AND bundle_epoch>=member_since));
CREATE POLICY bundle_create ON bundle FOR INSERT WITH CHECK (bundle_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND EXISTS (SELECT 1 FROM member WHERE member_stream_id=bundle_stream_id AND member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND member_accepted AND member_role<>'viewer'));
CREATE POLICY operation_read ON operation FOR SELECT USING (operation_stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid OR EXISTS (SELECT 1 FROM member WHERE member_stream_id=operation_stream_id AND member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND member_accepted AND operation_position>member_after));
CREATE POLICY operation_create ON operation FOR INSERT WITH CHECK (operation_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND EXISTS (SELECT 1 FROM member WHERE member_stream_id=operation_stream_id AND member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND member_accepted AND member_role<>'viewer'));
CREATE POLICY ack_read ON ack FOR SELECT USING (ack_stream_id=NULLIF(current_setting('sillok.manager',true),'')::uuid OR EXISTS (SELECT 1 FROM member WHERE member_stream_id=ack_stream_id AND member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND member_accepted));
CREATE POLICY ack_create ON ack FOR INSERT WITH CHECK (ack_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND EXISTS (SELECT 1 FROM member WHERE member_stream_id=ack_stream_id AND member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND member_accepted));
CREATE POLICY ack_update ON ack FOR UPDATE USING (ack_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND EXISTS (SELECT 1 FROM member WHERE member_stream_id=ack_stream_id AND member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND member_accepted)) WITH CHECK (ack_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND EXISTS (SELECT 1 FROM member WHERE member_stream_id=ack_stream_id AND member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid AND member_accepted));
