-- Delivery tokens are encrypted and bound to the authenticated device and current login.
CREATE TABLE endpoint (
    endpoint_device_id uuid NOT NULL,
    endpoint_login_id uuid NOT NULL,
    endpoint_box bytea NOT NULL,
    endpoint_slow boolean NOT NULL,
    endpoint_next timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    endpoint_updated timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT endpoint_pk PRIMARY KEY (endpoint_device_id),
    CONSTRAINT endpoint_fk1 FOREIGN KEY (endpoint_device_id) REFERENCES device(device_id) ON DELETE CASCADE,
    CONSTRAINT endpoint_fk2 FOREIGN KEY (endpoint_login_id) REFERENCES login(login_id) ON DELETE CASCADE,
    CONSTRAINT endpoint_ck1 CHECK (octet_length(endpoint_box) BETWEEN 64 AND 16384)
);
CREATE INDEX endpoint_login_id_idx ON endpoint (endpoint_login_id);
CREATE INDEX endpoint_next_idx ON endpoint (endpoint_next);
CREATE INDEX endpoint_updated_idx ON endpoint (endpoint_updated);

ALTER TABLE endpoint ENABLE ROW LEVEL SECURITY;
ALTER TABLE endpoint FORCE ROW LEVEL SECURITY;
CREATE POLICY endpoint_self ON endpoint FOR ALL
    USING (endpoint_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid)
    WITH CHECK (endpoint_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid
        AND EXISTS (SELECT 1 FROM login WHERE login_id=endpoint_login_id AND login_device_id=endpoint_device_id AND login_revoked IS NULL));

-- Only a post-commit wake transaction sets this local stream. It conveys no membership write authority.
CREATE POLICY member_notify ON member FOR SELECT
    USING (member_stream_id=NULLIF(current_setting('sillok.wake',true),'')::uuid AND member_accepted);
CREATE POLICY endpoint_notify ON endpoint FOR SELECT
    USING (EXISTS (SELECT 1 FROM member WHERE member_stream_id=NULLIF(current_setting('sillok.wake',true),'')::uuid AND member_device_id=endpoint_device_id AND member_accepted));
CREATE POLICY endpoint_pace ON endpoint FOR UPDATE
    USING (EXISTS (SELECT 1 FROM member WHERE member_stream_id=NULLIF(current_setting('sillok.wake',true),'')::uuid AND member_device_id=endpoint_device_id AND member_accepted))
    WITH CHECK (EXISTS (SELECT 1 FROM member WHERE member_stream_id=NULLIF(current_setting('sillok.wake',true),'')::uuid AND member_device_id=endpoint_device_id AND member_accepted));
