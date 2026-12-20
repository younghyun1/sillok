-- Only an authenticated PKCE exchange may spend the original invitation.
ALTER TABLE challenge ADD COLUMN challenge_enrollment bytea,
    ADD CONSTRAINT challenge_ck3 CHECK (challenge_enrollment IS NULL OR octet_length(challenge_enrollment) = 32);

-- Fail closed on a restored database paired with the wrong server key.
CREATE TABLE account_binding (
    account_binding_id boolean NOT NULL DEFAULT true,
    account_binding_digest bytea NOT NULL,
    CONSTRAINT account_binding_pk PRIMARY KEY (account_binding_id),
    CONSTRAINT account_binding_ck1 CHECK (account_binding_id AND octet_length(account_binding_digest)=32)
);

-- A random handle identifies the relying party user to their authenticator.
-- The public account identifier and the keyed username lookup remain separate.
CREATE TABLE authenticator (
    authenticator_id uuid NOT NULL DEFAULT uuidv7(),
    authenticator_account_id uuid NOT NULL,
    authenticator_version bigint NOT NULL DEFAULT 1,
    authenticator_password bytea,
    authenticator_otp bytea,
    authenticator_step bigint,
    CONSTRAINT authenticator_pk PRIMARY KEY (authenticator_id),
    CONSTRAINT authenticator_uk1 UNIQUE (authenticator_account_id),
    CONSTRAINT authenticator_fk1 FOREIGN KEY (authenticator_account_id) REFERENCES account(account_id) ON DELETE CASCADE,
    CONSTRAINT authenticator_ck1 CHECK (authenticator_version > 0),
    CONSTRAINT authenticator_ck2 CHECK (
        (authenticator_password IS NULL AND authenticator_otp IS NULL AND authenticator_step IS NULL) OR
        (authenticator_password IS NOT NULL AND authenticator_otp IS NOT NULL AND authenticator_step IS NOT NULL
         AND octet_length(authenticator_password) BETWEEN 48 AND 1024 AND octet_length(authenticator_otp) BETWEEN 48 AND 512
         AND authenticator_step >= 0))
);

CREATE TABLE passkey (
    passkey_id uuid NOT NULL DEFAULT uuidv7(),
    passkey_authenticator_id uuid NOT NULL,
    passkey_digest bytea NOT NULL,
    passkey_credential bytea NOT NULL,
    passkey_created timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT passkey_pk PRIMARY KEY (passkey_id),
    CONSTRAINT passkey_uk1 UNIQUE (passkey_digest),
    CONSTRAINT passkey_fk1 FOREIGN KEY (passkey_authenticator_id) REFERENCES authenticator(authenticator_id) ON DELETE CASCADE,
    CONSTRAINT passkey_ck1 CHECK (octet_length(passkey_digest) = 32 AND octet_length(passkey_credential) BETWEEN 48 AND 32768)
);
CREATE INDEX passkey_authenticator_id_created_idx ON passkey(passkey_authenticator_id, passkey_created);
CREATE INDEX passkey_created_idx ON passkey(passkey_created);

CREATE TABLE backup_code (
    backup_code_id uuid NOT NULL DEFAULT uuidv7(),
    backup_code_authenticator_id uuid NOT NULL,
    backup_code_digest bytea NOT NULL,
    CONSTRAINT backup_code_pk PRIMARY KEY (backup_code_id),
    CONSTRAINT backup_code_uk1 UNIQUE (backup_code_digest),
    CONSTRAINT backup_code_fk1 FOREIGN KEY (backup_code_authenticator_id) REFERENCES authenticator(authenticator_id) ON DELETE CASCADE,
    CONSTRAINT backup_code_ck1 CHECK (octet_length(backup_code_digest) = 32)
);
CREATE INDEX backup_code_authenticator_id_idx ON backup_code(backup_code_authenticator_id);

ALTER TABLE audit DROP CONSTRAINT audit_ck1,
    ADD CONSTRAINT audit_ck1 CHECK (audit_kind IN ('admit','login','logout','reuse','revoke','create','rotate','accept','collision','restore','disable','credentials','recover'));

DO $grants$
BEGIN
    IF current_user = 'sillok_migrator' AND EXISTS (SELECT FROM pg_roles WHERE rolname = 'sillok_runtime') THEN
        GRANT SELECT, INSERT ON account_binding TO sillok_runtime;
        GRANT SELECT, INSERT, UPDATE ON authenticator TO sillok_runtime;
        GRANT SELECT, INSERT, UPDATE, DELETE ON passkey TO sillok_runtime;
        GRANT SELECT, INSERT, DELETE ON backup_code TO sillok_runtime;
    END IF;
END
$grants$;
