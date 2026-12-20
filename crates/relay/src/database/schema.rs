//! PostgreSQL mappings for the encrypted relay. Timestamps use Diesel's native Jiff bindings.

/// Closed PostgreSQL authorization type shared by the checked row models.
#[derive(diesel::sql_types::SqlType, diesel::query_builder::QueryId)]
#[diesel(postgres_type(name = "member_role_kind"))]
pub struct MemberRoleKind;

diesel::table! {
    account (account_id) {
        account_id -> Uuid,
        account_subject -> Bytea,
        account_admin -> Bool,
        account_enabled -> Bool,
        account_quota -> Int8,
        account_used -> Int8,
        account_created -> Timestamptz,
    }
}

diesel::table! {
    device (device_id) {
        device_id -> Uuid,
        device_account_id -> Uuid,
        device_identity -> Bytea,
        device_enabled -> Bool,
        device_created -> Timestamptz,
    }
}

diesel::table! {
    enrollment (enrollment_id) {
        enrollment_id -> Uuid,
        enrollment_digest -> Bytea,
        enrollment_admin -> Bool,
        enrollment_subject -> Nullable<Bytea>,
        enrollment_expires -> Timestamptz,
        enrollment_used -> Nullable<Timestamptz>,
        enrollment_created -> Timestamptz,
    }
}

diesel::table! {
    challenge (challenge_id) {
        challenge_id -> Uuid,
        challenge_state -> Bytea,
        challenge_method -> Text,
        challenge_port -> Int4,
        challenge_pkce -> Text,
        challenge_expires -> Timestamptz,
        challenge_enrollment -> Nullable<Bytea>,
    }
}

diesel::table! {
    login (login_id) {
        login_id -> Uuid,
        login_device_id -> Uuid,
        login_access -> Bytea,
        login_expires -> Timestamptz,
        login_strong -> Timestamptz,
        login_end -> Timestamptz,
        login_revoked -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    renewal (renewal_id) {
        renewal_id -> Uuid,
        renewal_login_id -> Uuid,
        renewal_digest -> Bytea,
        renewal_used -> Nullable<Timestamptz>,
        renewal_created -> Timestamptz,
    }
}

diesel::table! {
    stream (stream_id) {
        stream_id -> Uuid,
        stream_archive_id -> Uuid,
        stream_epoch -> Int8,
        stream_generation -> Uuid,
        stream_position -> Int8,
        stream_pin -> Bytea,
        stream_creator_id -> Uuid,
        stream_members -> Int4,
        stream_bytes -> Int8,
        stream_updated -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::MemberRoleKind;
    member (member_stream_id, member_device_id) {
        member_stream_id -> Uuid,
        member_device_id -> Uuid,
        member_account_id -> Uuid,
        member_role -> MemberRoleKind,
        member_joined -> Int8,
        member_since -> Int8,
        member_after -> Int8,
        member_accepted -> Bool,
    }
}

diesel::table! {
    roster (roster_stream_id, roster_epoch) {
        roster_stream_id -> Uuid,
        roster_epoch -> Int8,
        roster_owner_id -> Uuid,
        roster_body -> Bytea,
        roster_snapshot -> Nullable<Bytea>,
        roster_created -> Timestamptz,
    }
}

diesel::table! {
    parcel (parcel_id) {
        parcel_id -> Uuid,
        parcel_stream_id -> Uuid,
        parcel_epoch -> Int8,
        parcel_device_id -> Uuid,
        parcel_invitation_id -> Uuid,
        parcel_expires -> Timestamptz,
        parcel_body -> Bytea,
        parcel_accepted -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    bundle (bundle_id) {
        bundle_id -> Uuid,
        bundle_stream_id -> Uuid,
        bundle_device_id -> Uuid,
        bundle_epoch -> Int8,
        bundle_size -> Int4,
        bundle_proof -> Bytea,
        bundle_created -> Timestamptz,
    }
}

diesel::table! {
    operation (operation_stream_id, operation_position) {
        operation_stream_id -> Uuid,
        operation_position -> Int8,
        operation_device_id -> Uuid,
        operation_event_id -> Uuid,
        operation_bundle_id -> Uuid,
        operation_hash -> Bytea,
        operation_sealed -> Bytea,
        operation_size -> Int4,
        operation_created -> Timestamptz,
    }
}

diesel::table! {
    ack (ack_stream_id, ack_device_id) {
        ack_stream_id -> Uuid,
        ack_device_id -> Uuid,
        ack_position -> Int8,
        ack_updated -> Timestamptz,
    }
}

diesel::table! {
    audit (audit_id) {
        audit_id -> Uuid,
        audit_actor_id -> Nullable<Uuid>,
        audit_device_id -> Nullable<Uuid>,
        audit_stream_id -> Nullable<Uuid>,
        audit_kind -> Text,
        audit_at -> Timestamptz,
    }
}

diesel::table! {
    endpoint (endpoint_device_id) {
        endpoint_device_id -> Uuid,
        endpoint_login_id -> Uuid,
        endpoint_box -> Bytea,
        endpoint_slow -> Bool,
        endpoint_next -> Timestamptz,
        endpoint_updated -> Timestamptz,
    }
}

diesel::table! {
    recovery (recovery_stream_id) {
        recovery_stream_id -> Uuid,
        recovery_previous_id -> Uuid,
        recovery_generation_id -> Uuid,
        recovery_restored -> Int8,
        recovery_body -> Nullable<Bytea>,
    }
}

diesel::table! {
    maintenance (maintenance_id) {
        maintenance_id -> Bool,
        maintenance_pending -> Bool,
    }
}

diesel::table! {
    retirement (retirement_stream_id,retirement_device_id){
        retirement_stream_id -> Uuid,
        retirement_device_id -> Uuid,
    }
}

diesel::table! {
    account_binding (account_binding_id) {
        account_binding_id -> Bool,
        account_binding_digest -> Bytea,
    }
}

diesel::table! {
    authenticator (authenticator_id) {
        authenticator_id -> Uuid,
        authenticator_account_id -> Uuid,
        authenticator_version -> Int8,
        authenticator_password -> Nullable<Bytea>,
        authenticator_otp -> Nullable<Bytea>,
        authenticator_step -> Nullable<Int8>,
    }
}

diesel::table! {
    passkey (passkey_id) {
        passkey_id -> Uuid,
        passkey_authenticator_id -> Uuid,
        passkey_digest -> Bytea,
        passkey_credential -> Bytea,
        passkey_created -> Timestamptz,
    }
}

diesel::table! {
    backup_code (backup_code_id) {
        backup_code_id -> Uuid,
        backup_code_authenticator_id -> Uuid,
        backup_code_digest -> Bytea,
    }
}

diesel::allow_tables_to_appear_in_same_query!(
    authenticator,
    passkey,
    backup_code,
    retirement,
    maintenance,
    recovery,
    endpoint,
    account,
    device,
    enrollment,
    challenge,
    login,
    renewal,
    stream,
    member,
    roster,
    parcel,
    bundle,
    operation,
    ack,
    audit
);
