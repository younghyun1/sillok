-- Keycloak owns its schema but never receives a PostgreSQL administrator credential.
BEGIN;
CREATE ROLE sillok_identity LOGIN NOSUPERUSER NOINHERIT NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;
REVOKE ALL ON DATABASE identity FROM PUBLIC;
GRANT CONNECT ON DATABASE identity TO sillok_identity;
REVOKE ALL ON SCHEMA public FROM PUBLIC;
GRANT CREATE, USAGE ON SCHEMA public TO sillok_identity;
DO $credential$
DECLARE
    login_secret text := btrim(pg_read_file('/run/secrets/identity_password'), E'\r\n');
BEGIN
    IF login_secret !~ '^[A-Za-z0-9_-]{43}$' THEN
        RAISE EXCEPTION 'Invalid identity database credential';
    END IF;
    EXECUTE format('ALTER ROLE sillok_identity PASSWORD %L', login_secret);
END
$credential$;
COMMIT;
