-- Run once as the database administrator in a dedicated database called sillok.
-- Set login authentication externally. Neither role receives a password in this script.
BEGIN;
CREATE ROLE sillok_migrator LOGIN NOSUPERUSER NOINHERIT NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;
CREATE ROLE sillok_runtime LOGIN NOSUPERUSER NOINHERIT NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;
REVOKE ALL ON DATABASE sillok FROM PUBLIC;
GRANT CONNECT ON DATABASE sillok TO sillok_migrator, sillok_runtime;
REVOKE ALL ON SCHEMA public FROM PUBLIC;
GRANT CREATE, USAGE ON SCHEMA public TO sillok_migrator;
GRANT USAGE ON SCHEMA public TO sillok_runtime;
ALTER ROLE sillok_runtime SET statement_timeout = '12s';
ALTER ROLE sillok_runtime SET idle_in_transaction_session_timeout = '20s';
ALTER ROLE sillok_runtime SET row_security = on;
COMMIT;
