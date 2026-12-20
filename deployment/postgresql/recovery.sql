-- On a dedicated, isolated restore only. Do not install this role during normal provisioning.
-- The operator explicitly enables login after provisioning a fresh authentication method.
BEGIN;
CREATE ROLE sillok_recovery NOLOGIN NOSUPERUSER NOINHERIT NOCREATEDB NOCREATEROLE NOREPLICATION BYPASSRLS;
GRANT CONNECT ON DATABASE sillok TO sillok_recovery;
GRANT USAGE ON SCHEMA public TO sillok_recovery;
GRANT USAGE ON TYPE public.member_role_kind TO sillok_recovery;

-- Revoke restored login state without exposing passwords, OTP seeds or bearer token digests.
GRANT SELECT (login_revoked), UPDATE (login_revoked) ON public.login TO sillok_recovery;
GRANT SELECT (enrollment_used), DELETE ON public.enrollment TO sillok_recovery;
GRANT DELETE ON public.challenge, public.backup_code, public.endpoint, public.ack TO sillok_recovery;

-- Verify the signed roster and stream prefix. The repair may append, never rewrite old operations.
GRANT SELECT ON public.member, public.stream TO sillok_recovery;
GRANT SELECT (device_id, device_account_id, device_enabled, device_identity) ON public.device TO sillok_recovery;
GRANT SELECT (roster_stream_id, roster_epoch, roster_body) ON public.roster TO sillok_recovery;
GRANT SELECT (account_id, account_enabled, account_used, account_quota), UPDATE (account_used) ON public.account TO sillok_recovery;
GRANT SELECT (operation_stream_id, operation_position, operation_hash, operation_sealed), INSERT ON public.operation TO sillok_recovery;
GRANT SELECT (bundle_id), INSERT ON public.bundle TO sillok_recovery;
GRANT UPDATE (stream_generation, stream_position, stream_bytes, stream_updated) ON public.stream TO sillok_recovery;

GRANT SELECT, UPDATE (maintenance_pending) ON public.maintenance TO sillok_recovery;
GRANT SELECT, INSERT, DELETE, UPDATE (recovery_body) ON public.recovery TO sillok_recovery;
GRANT INSERT ON public.audit TO sillok_recovery;
COMMIT;
