-- Refuse to discard credentials or make the existing audit history unreadable.
DO $check$
BEGIN
    IF EXISTS (SELECT FROM authenticator) OR EXISTS (SELECT FROM audit WHERE audit_kind IN ('credentials','recover')) THEN
        RAISE EXCEPTION 'Account credentials or security history exist. Restore a verified backup instead.';
    END IF;
END
$check$;
ALTER TABLE audit DROP CONSTRAINT audit_ck1,
    ADD CONSTRAINT audit_ck1 CHECK (audit_kind IN ('admit','login','logout','reuse','revoke','create','rotate','accept','collision','restore','disable'));
DROP TABLE account_binding, backup_code, passkey, authenticator;
ALTER TABLE challenge DROP COLUMN challenge_enrollment;
