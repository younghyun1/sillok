DO $grants$
BEGIN
    IF current_user = 'sillok_migrator' AND EXISTS (SELECT FROM pg_roles WHERE rolname = 'sillok_runtime') THEN
        REVOKE ALL ON account, device, stream, parcel, ack, renewal, member, login, endpoint, enrollment, challenge, roster, bundle, operation, audit FROM sillok_runtime;
        REVOKE USAGE ON TYPE member_role_kind FROM sillok_runtime;
    END IF;
END
$grants$;
