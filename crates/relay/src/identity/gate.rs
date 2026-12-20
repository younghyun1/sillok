//! The relay is the relying party. Only this exact HTTPS origin can authenticate a device.
use super::{
    budget::Budget,
    credential::{Bundle, Grant, Identity, Secret},
    protocol::Reply,
    secrets::{Keys, Name},
    tickets::{Destination, Ticket, Tickets},
};
use crate::{
    database::{challenge, connect::Pool},
    error::{Error, Result},
};
use jiff::{SignedDuration, Timestamp};
use sillok_link::origin::Origin;
use sillok_wire::authorization::{Exchange, Start, Target, valid};
use std::{sync::Arc, time::Duration};
use url::Url;
use webauthn_rs::prelude::{Webauthn, WebauthnBuilder};

pub struct Gate {
    pub keys: Arc<Keys>,
    pub budget: Budget,
    pub tickets: Tickets,
    pub webauthn: Option<Webauthn>,
}

impl Gate {
    /// IP-based loopback fixtures can exercise passwords. Real passkeys require a DNS RP ID.
    pub fn new(origin: &Origin, key: &str) -> Result<Self> {
        let keys = match Keys::load(key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let budget = match Budget::new() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let url = match Url::parse(origin.as_str()) {
            Ok(url) => url,
            Err(_) => return Err(Error::Config),
        };
        let webauthn = match url.domain() {
            Some(domain) => {
                let builder = match WebauthnBuilder::new(domain, &url) {
                    Ok(value) => value,
                    Err(_) => return Err(Error::Config),
                };
                match builder
                    .rp_name("Sillok")
                    .allow_any_port(false)
                    .allow_subdomains(false)
                    .timeout(Duration::from_secs(90))
                    .build()
                {
                    Ok(value) => Some(value),
                    Err(_) => return Err(Error::Config),
                }
            }
            None if url.host_str() == Some("127.0.0.1") => None,
            None => return Err(Error::Config),
        };
        Ok(Self {
            keys: Arc::new(keys),
            budget,
            tickets: Tickets::default(),
            webauthn,
        })
    }

    /// Shared canonical form for login and administrator-bound invitations.
    pub fn name(raw: String) -> Result<Name> {
        match Name::try_new(raw) {
            Ok(name) => Ok(name),
            Err(_) => Err(Error::Invalid),
        }
    }

    /// Never refresh the five minute authentication window by starting another settings step.
    pub fn fresh(at: Timestamp) -> Result<()> {
        let delta = Timestamp::now().duration_since(at);
        if delta > SignedDuration::from_mins(5) || delta < SignedDuration::from_secs(-30) {
            return Err(Error::Unauthorized);
        }
        Ok(())
    }

    /// Settings-only ceremonies can never yield a client session. A login requires an existing challenge.
    pub async fn destination(
        pool: &Pool,
        state: Option<&str>,
        name: Option<Name>,
    ) -> Result<Destination> {
        if let Some(state) = state {
            let start = match challenge::lookup(pool, state, false).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if start.enrollment.is_some() {
                return Err(Error::Unauthorized);
            }
            return Ok(Destination::Login(start));
        }
        match name {
            Some(value) => Ok(Destination::Settings(value)),
            None => Err(Error::Invalid),
        }
    }

    /// Hand the public client a one-use code only. Do not put web authorization codes in URL history.
    pub async fn grant(
        &self,
        start: Start,
        user: Identity,
        initial: Option<Bundle>,
        at: Timestamp,
    ) -> Result<Reply> {
        match Self::fresh(at) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if start.enrollment.is_some() != initial.is_some() {
            return Err(Error::Unauthorized);
        }
        let grant = Grant {
            user,
            initial,
            strong: at,
        };
        let state = *blake3::hash(start.state.as_bytes()).as_bytes();
        let code = match self.tickets.issue(Ticket::Exchange { state, grant }).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let raw = match start.target {
            Target::Desktop => format!("http://127.0.0.1:{}/callback", start.port),
            Target::Mobile => "sillok://account/callback".into(),
            Target::Web => {
                return Ok(Reply::Web {
                    state: Secret(start.state),
                    code,
                });
            }
        };
        let mut url = match Url::parse(&raw) {
            Ok(url) => url,
            Err(_) => return Err(Error::Config),
        };
        url.query_pairs_mut()
            .append_pair("state", &start.state)
            .append_pair("code", &code.0);
        Ok(Reply::Approved {
            redirect: Secret(url.into()),
        })
    }

    /// The redeeming device needs the signed verifier, the exact state and the original invitation.
    pub async fn redeem(&self, pending: &Start, exchange: &Exchange) -> Result<Grant> {
        let expected = match exchange.invite.as_deref() {
            Some(value) if valid(value) => Some(*blake3::hash(value.as_bytes()).as_bytes()),
            None => None,
            Some(_) => return Err(Error::Unauthorized),
        };
        if expected != pending.enrollment {
            return Err(Error::Unauthorized);
        }
        let token = match self.tickets.take(&exchange.code).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Ticket::Exchange { state, grant } = token else {
            return Err(Error::Unauthorized);
        };
        if &state != blake3::hash(exchange.state.as_bytes()).as_bytes()
            || grant.initial.is_some() != expected.is_some()
        {
            return Err(Error::Unauthorized);
        }
        match Self::fresh(grant.strong) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(grant)
    }
}
