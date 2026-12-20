//! Map failures into finite, redacted states for offline handling. No paths or provider bodies.
use sillok::local::api::Reply;
use sillok_replica::error::Error as Runtime;
use uuid::Uuid;

pub type Result<T> = std::result::Result<T, Fault>;

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum Fault {
    #[error("Unlock this vault to continue.")]
    Locked,
    #[error("Could not open the encrypted vault. Check your credentials and available storage.")]
    Access,
    #[error("This item changed. Reopen it to resolve the change.")]
    Conflict,
    #[error("This operation is unavailable while offline.")]
    Offline,
    #[error("Sign in again to continue synchronization.")]
    SignIn,
    #[error("Check the server certificate and requested security mode.")]
    Trust,
    #[error("The selected archive does not allow this change.")]
    Denied,
    #[error("{detail}")]
    Invalid { detail: String },
    #[error("The operation could not be completed.")]
    Failed,
}

impl Fault {
    /// Setup has no prior credentials to protect. Report finite local diagnostics,
    /// never SQL text, filenames, passphrases or a recovery kit.
    pub(crate) fn enrollment(value: &sillok::error::SillokError) -> Self {
        use sillok::error::SillokError;
        let code = match value {
            SillokError::Io(error) => format!("storage {:?}", error.kind()),
            SillokError::Sqlite(error) => match error.sqlite_error() {
                Some(details) => format!("database code {}", details.extended_code),
                None => "local database error".to_owned(),
            },
            error => error.code().to_owned(),
        };
        Self::Invalid {
            detail: format!("Could not create the local vault ({code})."),
        }
    }

    /// Only internal codes cross the process boundary.
    pub fn code(code: &str) -> Self {
        match code {
            "vault_locked" => Self::Locked,
            "sign_in" => Self::SignIn,
            "offline" | "connection_failed" => Self::Offline,
            "tls_policy" | "verify_archive" => Self::Trust,
            "missing_reference" => {
                "A category, parent or archive is unavailable. Edit the saved view to repair it."
                    .into()
            }
            "permission_denied" | "access_denied" | "denied" => Self::Denied,
            "edit_conflict" | "conflict" | "version_conflict" => Self::Conflict,
            _ => Self::Failed,
        }
    }

    /// Convert remote replies without copying server-controlled messages.
    pub fn reply(value: Reply) -> Result<Reply> {
        match value {
            Reply::Failure { code, .. } => Err(Self::code(&code)),
            other => Ok(other),
        }
    }
}

impl From<Runtime> for Fault {
    fn from(value: Runtime) -> Self {
        match value {
            Runtime::Store(error) => Self::code(error.code()),
            other => Self::code(other.code()),
        }
    }
}

impl From<&'static str> for Fault {
    fn from(value: &'static str) -> Self {
        Self::Invalid {
            detail: value.into(),
        }
    }
}

impl From<sillok_wire::Error> for Fault {
    fn from(_: sillok_wire::Error) -> Self {
        Self::Access
    }
}

impl From<serde_json::Error> for Fault {
    fn from(_: serde_json::Error) -> Self {
        Self::Failed
    }
}

/// Parse only non-null canonical identifiers.
pub fn id(raw: &str) -> Result<Uuid> {
    match Uuid::parse_str(raw) {
        Ok(value) if !value.is_nil() => Ok(value),
        _ => Err("Choose a valid identifier.".into()),
    }
}

/// Native forms represent an unset relation as an empty string.
pub fn optional(raw: &str) -> Result<Option<Uuid>> {
    if raw.is_empty() {
        return Ok(None);
    }
    let value = match id(raw) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Some(value))
}
