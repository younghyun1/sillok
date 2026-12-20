-- A disabled device retains every key it previously received. Until an owner
-- signs a replacement roster, reject new ciphertext under that shared key.
CREATE TABLE retirement (
    retirement_stream_id uuid NOT NULL,
    retirement_device_id uuid NOT NULL,
    CONSTRAINT retirement_pk PRIMARY KEY(retirement_stream_id,retirement_device_id),
    CONSTRAINT retirement_member_fk FOREIGN KEY(retirement_stream_id,retirement_device_id)
        REFERENCES member(member_stream_id,member_device_id) ON DELETE CASCADE
);
CREATE INDEX retirement_device_idx ON retirement(retirement_device_id,retirement_stream_id);

-- Backfill old revocations before the runtime can observe this migration.
CREATE POLICY member_backfill ON member FOR SELECT TO CURRENT_USER USING (true);
INSERT INTO retirement SELECT member_stream_id,member_device_id FROM member JOIN device
    ON device_id=member_device_id WHERE NOT device_enabled;
DROP POLICY member_backfill ON member;

ALTER TABLE retirement ENABLE ROW LEVEL SECURITY;
ALTER TABLE retirement FORCE ROW LEVEL SECURITY;
CREATE POLICY retirement_read ON retirement FOR SELECT USING (
    EXISTS(SELECT 1 FROM member WHERE member_stream_id=retirement_stream_id
        AND member_device_id=NULLIF(current_setting('sillok.device',true),'')::uuid)
);
-- Discover only the retiring account's disabled device for this transaction.
CREATE POLICY member_retire ON member FOR SELECT USING (
    member_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid
    AND member_device_id=NULLIF(current_setting('sillok.retiring',true),'')::uuid
    AND EXISTS(SELECT 1 FROM device WHERE device_id=member_device_id AND NOT device_enabled)
);
CREATE POLICY retirement_write ON retirement FOR INSERT WITH CHECK (
    retirement_device_id=NULLIF(current_setting('sillok.retiring',true),'')::uuid
    AND EXISTS(SELECT 1 FROM device WHERE device_id=retirement_device_id AND NOT device_enabled
        AND device_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid)
);
CREATE POLICY endpoint_retire ON endpoint FOR DELETE USING (
    endpoint_device_id=NULLIF(current_setting('sillok.retiring',true),'')::uuid
    AND EXISTS(SELECT 1 FROM device WHERE device_id=endpoint_device_id AND NOT device_enabled
        AND device_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid)
);
CREATE POLICY endpoint_retire_read ON endpoint FOR SELECT USING (
    endpoint_device_id=NULLIF(current_setting('sillok.retiring',true),'')::uuid
    AND EXISTS(SELECT 1 FROM device WHERE device_id=endpoint_device_id AND NOT device_enabled
        AND device_account_id=NULLIF(current_setting('sillok.account',true),'')::uuid)
);

DO $grants$
BEGIN
    IF current_user = 'sillok_migrator' AND EXISTS (SELECT FROM pg_roles WHERE rolname = 'sillok_runtime') THEN
        GRANT SELECT, INSERT ON retirement TO sillok_runtime;
    END IF;
END
$grants$;
