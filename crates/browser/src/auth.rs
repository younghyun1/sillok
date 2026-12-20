//! PKCE and device-bound web renewal on the pinned origin.
use crate::{
    bindings::decode,
    error::{Error, Result},
    flow::{Flow, Next},
    service::Account,
};
use serde::Deserialize;
use sillok::vault::profile::Vault;
use sillok_wire::authorization::{Pending, Start, Target, s256};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Callback {
    state: String,
    code: String,
    invite: Option<String>,
}

impl Flow {
    /// Hold the PKCE verifier inside the worker across the system authentication window.
    pub fn auth(
        &mut self,
        vault: &mut Vault,
        kind: &str,
        body: &str,
        origin: &str,
    ) -> Result<String> {
        match kind {
            "begin" => {
                match vault.signing_in(origin, false) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                let pending = match Pending::new() {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let mut start = Start {
                    target: Target::Web,
                    port: 0,
                    state: pending.state.clone(),
                    challenge: s256(&pending.verifier),
                    enrollment: None,
                };
                let invite: Option<String> = match decode(body) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let invite = invite.map(zeroize::Zeroizing::new);
                match start.enroll(invite.as_ref().map(|code| code.as_str())) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
                self.login = Some(pending);
                self.post("auth/begin", &start, 16384, Next::Account(Account::Browser))
            }
            "exchange" => {
                let args: Callback = match decode(body) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if self.login.as_ref().is_none_or(|p| p.state != args.state) {
                    return Err(Error::Login);
                }
                let Some(pending) = self.login.take() else {
                    return Err(Error::Login);
                };
                let exchange = match vault.authorize(pending, args.code, &args.state, args.invite) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                self.post(
                    "auth/exchange",
                    &exchange,
                    4096,
                    Next::Account(Account::Login),
                )
            }
            "renew" => {
                let current = match vault.credentials() {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                let Some(auth) = current else {
                    return Err(Error::Login);
                };
                if auth.strict || auth.origin != origin {
                    return Err(Error::Trust);
                }
                let request = match vault.renewal(&auth.session) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                self.post(
                    "auth/refresh",
                    &request,
                    4096,
                    Next::Account(Account::Login),
                )
            }
            _ => Err(Error::Invalid),
        }
    }
}
