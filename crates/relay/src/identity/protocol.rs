//! Single-origin sign-in protocol. The browser can never supply a redirect URL or factor owner.
use super::credential::{Methods, Secret};
use serde::{Deserialize, Serialize};
use sillok_wire::authorization::Target;
use uuid::Uuid;
use webauthn_rs::prelude::{PublicKeyCredential, RegisterPublicKeyCredential};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Open {
        state: Option<String>,
    },
    Enroll {
        state: String,
        name: String,
    },
    Password {
        state: Option<String>,
        name: String,
        password: Secret,
        otp: Secret,
    },
    Discover {
        state: Option<String>,
        name: Option<String>,
    },
    Authenticate {
        ticket: Secret,
        credential: Box<PublicKeyCredential>,
    },
    Recover {
        name: String,
        password: Option<Secret>,
        first: Secret,
        second: Option<Secret>,
    },
    SetPassword {
        ticket: Secret,
        password: Secret,
    },
    VerifyOtp {
        ticket: Secret,
        otp: Secret,
    },
    AddPasskey {
        ticket: Secret,
    },
    Register {
        ticket: Secret,
        credential: Box<RegisterPublicKeyCredential>,
    },
    SaveCodes {
        ticket: Secret,
        proof: Secret,
    },
    RotateCodes {
        ticket: Secret,
    },
    RemovePasskey {
        ticket: Secret,
        id: Uuid,
    },
    DisablePassword {
        ticket: Secret,
    },
    SignOutAll {
        ticket: Secret,
    },
}

#[derive(Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Enroll,
    Settings,
    Reset,
}

#[derive(Serialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum Reply {
    Start {
        target: Option<Target>,
        enroll: bool,
        passkeys: bool,
    },
    Methods {
        ticket: Secret,
        mode: Mode,
        methods: Option<Methods>,
    },
    Pair {
        ticket: Secret,
        key: Secret,
        uri: Secret,
        pixels: Secret,
        width: usize,
    },
    Create {
        ticket: Secret,
        options: serde_json::Value,
    },
    Sign {
        ticket: Secret,
        options: serde_json::Value,
    },
    Codes {
        ticket: Secret,
        codes: Vec<Secret>,
    },
    Web {
        state: Secret,
        code: Secret,
    },
    Approved {
        redirect: Secret,
    },
    Changed,
}
