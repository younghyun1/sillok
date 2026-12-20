//! Authentication facts carry no PostgreSQL types. The repository must recheck them on every scoped read.
use crate::error::{Error, Result};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

/// Never implement Debug or Serialize for a principal. The bearer digest is for revocation checks.
#[derive(Copy, Clone)]
pub struct Principal {
    pub account: Uuid,
    pub device: Uuid,
    pub login: Uuid,
    pub access: [u8; 32],
    pub expires: Timestamp,
    pub strong: Timestamp,
    pub admin: bool,
}

impl Principal {
    /// Refresh does not extend the five-minute window for privileged operations.
    pub fn recent(&self) -> Result<()> {
        let at = Timestamp::now();
        if at.duration_since(self.strong) > SignedDuration::from_mins(5) || self.expires <= at {
            return Err(Error::Unauthorized);
        }
        Ok(())
    }
}

/// Read live sessions on both HTTP and QUIC. Credentials never enter an object cache.
pub(crate) trait Sessions: Sync {
    /// The lookup must check account and device status in addition to token expiry.
    fn resolve(&self, digest: [u8; 32]) -> impl Future<Output = Result<Principal>> + Send;
    /// An unhealthy permission boundary must fail readiness checks.
    fn ready(&self) -> impl Future<Output = Result<()>> + Send;
}
