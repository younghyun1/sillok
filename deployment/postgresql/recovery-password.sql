-- Optional Compose setup. The temporary password authenticates only the restore utility.
DO $setup$
DECLARE
    secret text := btrim(pg_read_file('/run/secrets/recovery_password'), E'\r\n');
BEGIN
    IF secret !~ '^[A-Za-z0-9_-]{43}$' THEN
        RAISE EXCEPTION 'Invalid recovery credential';
    END IF;
    EXECUTE format('ALTER ROLE sillok_recovery LOGIN PASSWORD %L VALID UNTIL %L', secret, now() + interval '24 hours');
END
$setup$;
