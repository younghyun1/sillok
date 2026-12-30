//! Closed, process-local command vocabulary. Database internals, arbitrary paths and keys are excluded.

#[cfg(not(target_arch = "wasm32"))]
use super::work::Invocation;
#[cfg(not(target_arch = "wasm32"))]
use crate::cli::output::outcome::Outcome as Output;
use crate::{
    error::SillokError as Error,
    vault::{archive::Archive, delivery::Click},
};
use serde::{Deserialize, Serialize};
use sillok_core::{
    action::Outcome,
    client::{Catalog, Detail, Draft, Entry, Mutation, Occasion, Page, Query, Ref, Report},
};
use uuid::Uuid;

/// Stable operations for all active front ends. The trusted owner supplies the actor and clock.
#[derive(Serialize, Deserialize)]
#[serde(
    tag = "request",
    content = "payload",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Request {
    State,
    Stamp,
    Security,
    Diagnostics,
    #[cfg(not(target_arch = "wasm32"))]
    Log,
    ClearDiagnostics,
    Connections,
    Members(Uuid),
    Network(Box<super::network::Control>),
    ToggleMute,
    TestAlert,
    Reminders,
    Resolve {
        handle: Uuid,
        click: Click,
    },
    ForgetDevice,
    Page(Query),
    Parents(crate::vault::parents::Lookup),
    Travel {
        request: sillok_core::client::Relocate,
        apply: bool,
    },
    Report {
        query: Query,
        days: u16,
    },
    Detail(Ref),
    Conflicts {
        archive: Option<Uuid>,
        before: Option<i64>,
    },
    Acknowledge {
        archive: Uuid,
        operation: Uuid,
    },
    HistoryPage {
        key: Ref,
        number: u32,
        limit: u16,
    },
    History {
        key: Ref,
        before: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u16>,
    },
    Patch {
        archive: Uuid,
        targets: Vec<sillok_core::client::Target>,
        action: sillok_core::client::Patch,
    },
    Save {
        archive: Uuid,
        mutations: Vec<Mutation>,
    },
    Snooze(Box<Occasion>),
    Act {
        id: Uuid,
        occasion: Box<Occasion>,
        outcome: Outcome,
        supersedes: Option<Uuid>,
    },
    Click {
        handle: Uuid,
        click: Click,
    },
    Archive {
        name: String,
        shared: bool,
    },
    Mute {
        key: Ref,
        muted: bool,
    },
    Draft {
        key: Ref,
        content: String,
    },
    Resume(Ref),
    Doctor,
    #[cfg(not(target_arch = "wasm32"))]
    Work(Box<Invocation>),
    Wait {
        generation: i64,
    },
    Lock,
    /// Subscribe to OS unlock without requesting any private data.
    WaitVisible,
    #[cfg(not(target_arch = "wasm32"))]
    DrainInbox,
}

/// Metadata for navigation and the active account. No vault keys leave the storage owner.
#[derive(Serialize, Deserialize)]
pub struct State {
    pub profile: Uuid,
    pub account: Uuid,
    pub device: Uuid,
    pub work: Uuid,
    pub personal: Uuid,
    pub generation: i64,
    pub wake: Option<i64>,
    pub archives: Vec<Archive>,
    pub catalog: Catalog,
}

/// The response is fully owned across the IPC boundary.
#[derive(Serialize, Deserialize)]
#[serde(
    tag = "reply",
    content = "payload",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Reply {
    #[cfg(not(target_arch = "wasm32"))]
    Queued,
    State(Box<State>),
    Security(Vec<crate::vault::security::Layer>),
    Stamp {
        profile: Uuid,
        account: Uuid,
        device: Uuid,
        generation: i64,
    },
    Connections(Box<super::network::Connections>),
    Network(super::network::Response),
    Members(Vec<super::network::Peer>),
    #[cfg(not(target_arch = "wasm32"))]
    Log(Box<sillok_logging::Report>),
    Diagnostics {
        wake: Option<i64>,
        muted: bool,
        issues: Vec<String>,
    },
    Reminders(Vec<crate::vault::foreground::Prompt>),
    Page(Page),
    Parents(crate::vault::parents::Matches),
    Report(Report),
    Detail(Box<Detail>),
    Snooze(crate::vault::snooze::Bounds),
    Conflicts(Vec<crate::vault::review::Review>),
    HistoryPage {
        pagination: sillok_core::paging::Pagination,
        rows: Vec<(i64, Entry)>,
    },
    History(Vec<(i64, Entry)>),
    Archive(Uuid),
    Draft(Option<Draft>),
    #[cfg(not(target_arch = "wasm32"))]
    Work(Output),
    Changed(i64),
    Locked,
    Ok,
    Failure {
        code: String,
        message: String,
        retry: bool,
    },
}

impl Reply {
    /// Keep the machine-readable code when crossing a local boundary.
    pub fn result(value: Result<Self, Error>) -> Self {
        match value {
            Ok(value) => value,
            Err(error) => Self::Failure {
                code: error.code().into(),
                message: error.to_string(),
                retry: error.is_retryable(),
            },
        }
    }

    /// Recover ordinary CLI failure semantics on the client.
    pub fn checked(self) -> Result<Self, Error> {
        match self {
            Self::Failure {
                code,
                message,
                retry,
            } => Err(Error::Remote {
                code,
                message,
                retry,
            }),
            value => Ok(value),
        }
    }
}

/// A definitive lock response permits create-only clients to use the local inbox.
pub fn locked() -> Error {
    Error::operation(
        "vault_locked",
        "Vault locked. Run sillok vault unlock or use --standalone.",
    )
}

/// A reply to the wrong request is a protocol error, never an empty result.
pub fn unexpected() -> Error {
    Error::operation(
        "ipc_protocol",
        "Unexpected local response. Check the helper version.",
    )
}
