-- Run once as database administrator in the dedicated Sillok database, after migrations.
-- Enable login separately only after restricting this role to a dedicated local OS principal.
BEGIN;
DO $check$
BEGIN
    IF current_database() <> 'sillok' OR to_regclass('public.account_binding') IS NULL THEN
        RAISE EXCEPTION 'A migrated, dedicated sillok database is required';
    END IF;
END
$check$;
CREATE ROLE sillok_backup NOLOGIN NOSUPERUSER NOINHERIT NOCREATEDB NOCREATEROLE NOREPLICATION BYPASSRLS CONNECTION LIMIT 1;
GRANT CONNECT ON DATABASE sillok TO sillok_backup;
GRANT USAGE ON SCHEMA public TO sillok_backup;
GRANT SELECT ON ALL TABLES IN SCHEMA public TO sillok_backup;
GRANT SELECT ON ALL SEQUENCES IN SCHEMA public TO sillok_backup;
ALTER DEFAULT PRIVILEGES FOR ROLE sillok_migrator IN SCHEMA public GRANT SELECT ON TABLES TO sillok_backup;
ALTER DEFAULT PRIVILEGES FOR ROLE sillok_migrator IN SCHEMA public GRANT SELECT ON SEQUENCES TO sillok_backup;
ALTER ROLE sillok_backup SET default_transaction_read_only = on;
ALTER ROLE sillok_backup SET statement_timeout = '12min';
ALTER ROLE sillok_backup SET idle_in_transaction_session_timeout = '2min';
COMMIT;
