-- Initial container only. The application sees its own login through a separate secret.
DO $setup$
DECLARE
    runtime_secret text := btrim(pg_read_file('/run/secrets/runtime_password'), E'\r\n');
    migration_secret text := btrim(pg_read_file('/run/secrets/migration_password'), E'\r\n');
BEGIN
    IF runtime_secret !~ '^[A-Za-z0-9_-]{43}$' OR migration_secret !~ '^[A-Za-z0-9_-]{43}$' OR runtime_secret = migration_secret THEN
        RAISE EXCEPTION 'Invalid database credentials';
    END IF;
    EXECUTE format('ALTER ROLE sillok_runtime PASSWORD %L', runtime_secret);
    EXECUTE format('ALTER ROLE sillok_migrator PASSWORD %L', migration_secret);
END
$setup$;
