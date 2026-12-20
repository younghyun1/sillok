//! Browser authorization code binding for the desktop app, mobile callbacks and the web origin.

use crate::{
    Error, Result, VERSION,
    device::{Device, Identity, Proof},
};
use data_encoding::BASE64URL_NOPAD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zeroize::{Zeroize, ZeroizeOnDrop};

/// 256 random bits for PKCE, state and opaque session credentials.
pub fn secret() -> Result<String> {
    let mut bytes = zeroize::Zeroizing::new([0u8; 32]);
    match getrandom::fill(bytes.as_mut()) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(BASE64URL_NOPAD.encode(bytes.as_ref()))
}

/// Strict RFC 7636 base64url output shape, including the short final symbol.
pub fn valid(text: &str) -> bool {
    text.len() == 43
        && matches!(BASE64URL_NOPAD.decode(text.as_bytes()),Ok(bytes) if bytes.len()==32)
}

/// S256 is mandatory on all clients.
pub fn s256(verifier: &str) -> String {
    BASE64URL_NOPAD.encode(&Sha256::digest(verifier.as_bytes()))
}

/// Ports are accepted only for literal IPv4 loopback. Web and mobile have fixed redirect paths.
#[derive(Serialize, Deserialize, Copy, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Desktop,
    Mobile,
    Web,
}

/// All URL fields are generated locally. There is no arbitrary redirect URI in the protocol.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {
    pub target: Target,
    pub port: u16,
    pub state: String,
    pub challenge: String,
    /// The client retains the original enrollment code until the signed exchange.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enrollment: Option<[u8; 32]>,
}

impl Start {
    /// Bind the invitation to the current challenge without putting a bearer secret in the URL.
    pub fn enroll(&mut self, invite: Option<&str>) -> Result<()> {
        self.enrollment = match invite {
            Some(value) if valid(value) => Some(*blake3::hash(value.as_bytes()).as_bytes()),
            Some(_) => return Err(Error::Invalid),
            None => None,
        };
        Ok(())
    }

    /// Only explicit loopback callbacks can select a port.
    pub fn validate(&self) -> Result<()> {
        if !valid(&self.state)
            || !valid(&self.challenge)
            || match self.target {
                Target::Desktop => self.port < 1024,
                Target::Mobile | Target::Web => self.port != 0,
            }
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

/// Kept by the initiating application. No local vault secret is used to sign in.
#[derive(Zeroize, ZeroizeOnDrop, Serialize, Deserialize)]
pub struct Pending {
    pub state: String,
    pub verifier: String,
}

impl Pending {
    /// Begin a new sign-in with independent anti-CSRF and verifier values.
    pub fn new() -> Result<Self> {
        let state = match secret() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let verifier = match secret() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self { state, verifier })
    }

    /// Take ownership on completion. The identity, actor and proof are tied to the browser flow.
    pub fn finish(
        mut self,
        code: String,
        state: &str,
        device: &Device,
        actor: Uuid,
        invite: Option<String>,
    ) -> Result<Exchange> {
        if self.state != state || code.is_empty() || code.len() > 4096 {
            return Err(Error::Authentication);
        }
        let identity = device.identity();
        let challenge = s256(&self.verifier);
        let proof = match device.attest(
            "authorize",
            &(VERSION, &self.state, &challenge, actor, &identity),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Exchange {
            state: std::mem::take(&mut self.state),
            verifier: std::mem::take(&mut self.verifier),
            code,
            device: identity,
            actor,
            invite,
            proof,
        })
    }
}

/// Only the code holder with the verifier, local device signer and an approved account can exchange.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exchange {
    pub state: String,
    pub verifier: String,
    pub code: String,
    pub device: Identity,
    pub actor: Uuid,
    pub invite: Option<String>,
    pub proof: Proof,
}

impl Drop for Exchange {
    fn drop(&mut self) {
        self.code.zeroize();
        self.verifier.zeroize();
        self.state.zeroize();
        self.invite.zeroize();
    }
}

impl Exchange {
    /// Require possession of both device signing keys before admitting a public identity.
    pub fn verify(&self, challenge: &str) -> Result<()> {
        if !valid(&self.verifier)
            || s256(&self.verifier) != challenge
            || !valid(&self.state)
            || self.code.is_empty()
            || self.code.len() > 4096
            || self.actor.is_nil()
            || self.device.device.is_nil()
        {
            return Err(Error::Authentication);
        }
        match self.device.recipient() {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        self.device.verify_proof(
            "authorize",
            &(VERSION, &self.state, challenge, self.actor, &self.device),
            &self.proof,
        )
    }
}

/// Renewal is device-bound even if the rotating refresh secret is copied.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Renew {
    pub device: Uuid,
    pub refresh: String,
    pub proof: Proof,
}

impl Renew {
    /// A renewal proof is valid for one single-use refresh credential.
    pub fn create(device: &Device, token: &str) -> Result<Self> {
        if !valid(token) {
            return Err(Error::Authentication);
        }
        let proof = match device.attest("rotate-session", &(VERSION, device.id, s256(token))) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self {
            device: device.id,
            refresh: token.to_owned(),
            proof,
        })
    }

    /// Bind the refresh operation to the identity pinned during setup.
    pub fn verify(&self, identity: &Identity) -> Result<()> {
        if !valid(&self.refresh) || self.device != identity.device {
            return Err(Error::Authentication);
        }
        identity.verify_proof(
            "rotate-session",
            &(VERSION, self.device, s256(&self.refresh)),
            &self.proof,
        )
    }
}

impl Drop for Renew {
    fn drop(&mut self) {
        self.refresh.zeroize();
    }
}
