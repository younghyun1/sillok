-- Run on the isolated restore after the last offline command has exited.
-- Refuse to drop a role that acquired unrelated dependencies.
BEGIN;
ALTER ROLE sillok_recovery NOLOGIN NOBYPASSRLS;
REVOKE ALL PRIVILEGES ON public.login, public.enrollment, public.challenge, public.backup_code,
    public.endpoint, public.ack, public.member, public.stream, public.device, public.roster, public.account,
    public.operation, public.bundle, public.maintenance, public.recovery, public.audit FROM sillok_recovery;
REVOKE USAGE ON TYPE public.member_role_kind FROM sillok_recovery;
REVOKE USAGE ON SCHEMA public FROM sillok_recovery;
REVOKE CONNECT ON DATABASE sillok FROM sillok_recovery;
DROP ROLE sillok_recovery;
COMMIT;
