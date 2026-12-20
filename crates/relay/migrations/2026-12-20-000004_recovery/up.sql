-- Keep the last owner authorization for offline clients. Only the offline recovery role writes here.
CREATE TABLE recovery (
    recovery_stream_id uuid NOT NULL,
    recovery_previous_id uuid NOT NULL,
    recovery_generation_id uuid NOT NULL DEFAULT uuidv7(),
    recovery_restored bigint NOT NULL,
    recovery_body bytea,
    CONSTRAINT recovery_pk PRIMARY KEY (recovery_stream_id),
    CONSTRAINT recovery_fk1 FOREIGN KEY (recovery_stream_id) REFERENCES stream(stream_id),
    CONSTRAINT recovery_uk1 UNIQUE (recovery_generation_id),
    CONSTRAINT recovery_ck1 CHECK (recovery_restored >= 0 AND recovery_previous_id <> recovery_generation_id),
    CONSTRAINT recovery_ck2 CHECK (octet_length(recovery_body) BETWEEN 1 AND 65536)
);
CREATE INDEX recovery_previous_id_idx ON recovery (recovery_previous_id);
CREATE INDEX recovery_pending_idx ON recovery (recovery_stream_id) WHERE recovery_body IS NULL;
ALTER TABLE recovery ENABLE ROW LEVEL SECURITY;
ALTER TABLE recovery FORCE ROW LEVEL SECURITY;
CREATE POLICY recovery_read ON recovery FOR SELECT USING (
    recovery_body IS NOT NULL AND EXISTS (
        SELECT FROM member WHERE member_stream_id=recovery_stream_id AND member_accepted
        AND member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid
        AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid
    )
);

-- The runtime must be able to detect pending archives even before binding any user.
CREATE TABLE maintenance (
    maintenance_id boolean NOT NULL,
    maintenance_pending boolean NOT NULL,
    CONSTRAINT maintenance_pk PRIMARY KEY (maintenance_id),
    CONSTRAINT maintenance_ck1 CHECK (maintenance_id)
);
INSERT INTO maintenance (maintenance_id, maintenance_pending) VALUES (true, false);

DO $grants$
BEGIN
    IF current_user = 'sillok_migrator' AND EXISTS (SELECT FROM pg_roles WHERE rolname = 'sillok_runtime') THEN
        GRANT SELECT ON maintenance, recovery TO sillok_runtime;
    END IF;
END
$grants$;
