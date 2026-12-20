//! Public clients share PKCE. Only the trusted application can deliver the mobile redirect.

use sillok_link::{Error, Result, loopback};
use sillok_wire::authorization::{Pending, Start, Target, s256};
use tokio::{
    sync::oneshot,
    time::{Duration, timeout},
};
use zeroize::Zeroizing;

pub(crate) enum Callback {
    Desktop(loopback::Callback),
    Mobile(oneshot::Receiver<String>),
}

impl Callback {
    /// Mobile platforms deliver a registered app URI. No listening socket is needed.
    pub async fn new(
        pending: &Pending,
        redirect: Option<oneshot::Receiver<String>>,
    ) -> Result<(Self, Start)> {
        match redirect {
            Some(receiver) => Ok((
                Self::Mobile(receiver),
                Start {
                    target: Target::Mobile,
                    port: 0,
                    state: pending.state.clone(),
                    challenge: s256(&pending.verifier),
                    enrollment: None,
                },
            )),
            None => {
                let (callback, start) = match loopback::Callback::new(pending).await {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok((Self::Desktop(callback), start))
            }
        }
    }

    /// A callback belongs to the initiating process and is valid for one attempt.
    pub async fn receive(self, state: &str) -> Result<Zeroizing<String>> {
        match self {
            Self::Desktop(callback) => callback.receive(state).await,
            Self::Mobile(receiver) => match timeout(Duration::from_secs(300), receiver).await {
                Ok(Ok(value)) => parse(&Zeroizing::new(value), state),
                _ => Err(Error::InvalidCallback),
            },
        }
    }
}

/// Reject extra authority components, repeated parameters and mismatched app links.
fn parse(raw: &str, state: &str) -> Result<Zeroizing<String>> {
    if raw.len() > 16_384 || !raw.starts_with("sillok://account/callback?") {
        return Err(Error::InvalidCallback);
    }
    let url = match url::Url::parse(raw) {
        Ok(v) => v,
        Err(_) => return Err(Error::InvalidCallback),
    };
    if url.fragment().is_some() {
        return Err(Error::InvalidCallback);
    }
    let mut confirmed = false;
    let mut code = None;
    for (key, v) in url.query_pairs() {
        match key.as_ref() {
            "state" if !confirmed && v == state => confirmed = true,
            "code" if code.is_none() && !v.is_empty() && v.len() <= 4096 => {
                code = Some(Zeroizing::new(v.into_owned()))
            }
            _ => return Err(Error::InvalidCallback),
        }
    }
    match code {
        Some(value) if confirmed => Ok(value),
        _ => Err(Error::InvalidCallback),
    }
}

#[cfg(test)]
mod tests {
    use super::parse;
    #[test]
    fn redirect_is_bound_to_the_active_state() {
        let url = "sillok://account/callback?state=abc&code=ok";
        assert!(parse(url, "abc").is_ok());
        assert!(parse(url, "def").is_err());
        assert!(parse(&format!("{url}&state=abc"), "abc").is_err());
        assert!(parse(&format!("{url}#fragment"), "abc").is_err());
        assert!(parse("sillok://other/callback?state=abc&code=ok", "abc").is_err());
    }
}
