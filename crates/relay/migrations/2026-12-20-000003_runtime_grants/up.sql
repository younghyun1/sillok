-- Apply grants only for the dedicated role pair. Installations with other role names provision their own ACLs.
DO $grants$
BEGIN
    IF current_user = 'sillok_migrator' AND EXISTS (SELECT FROM pg_roles WHERE rolname = 'sillok_runtime') THEN
        GRANT USAGE ON TYPE member_role_kind TO sillok_runtime;
        GRANT SELECT, INSERT, UPDATE ON account, device, stream, ack, renewal TO sillok_runtime;
        GRANT SELECT, INSERT, UPDATE, DELETE ON member, parcel, login, endpoint, enrollment TO sillok_runtime;
        GRANT SELECT, INSERT, DELETE ON challenge TO sillok_runtime;
        GRANT SELECT, INSERT ON roster, bundle, operation TO sillok_runtime;
        GRANT INSERT ON audit TO sillok_runtime;
    END IF;
END
$grants$;
