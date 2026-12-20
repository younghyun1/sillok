-- Run as sillok_migrator after each migration, before starting the runtime.
BEGIN;
GRANT USAGE ON TYPE member_role_kind TO sillok_runtime;
GRANT SELECT, INSERT, UPDATE ON account, device, stream, ack, renewal TO sillok_runtime;
GRANT SELECT, INSERT, UPDATE, DELETE ON member, parcel, login, endpoint, enrollment TO sillok_runtime;
GRANT SELECT, INSERT, DELETE ON challenge TO sillok_runtime;
GRANT SELECT, INSERT ON roster, bundle, operation, retirement TO sillok_runtime;
GRANT INSERT ON audit TO sillok_runtime;
GRANT SELECT ON maintenance, recovery TO sillok_runtime;
COMMIT;
