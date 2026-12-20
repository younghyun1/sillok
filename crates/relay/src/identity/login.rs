//! Fresh account proofs for login and settings. Login credentials are unrelated to the vault password.
use super::{
    codes,
    credential::{Identity, Secret},
    gate::Gate,
    management, otp, password,
    protocol::Reply,
    tickets::{Destination, Editor, Purpose},
};
use crate::{
    database::{challenge, factors},
    error::{Error, Result},
    service::context::State,
};
use jiff::Timestamp;
use uuid::Uuid;

/// The target is stored by the original client. A page opened directly is limited to account settings.
pub async fn open(app: &State, state: Option<&str>) -> Result<Reply> {
    let (target, enroll) = match state {
        Some(value) => {
            let request = match challenge::lookup(&app.pool, value, false).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            (Some(request.target), request.enrollment.is_some())
        }
        None => (None, false),
    };
    Ok(Reply::Start {
        target,
        enroll,
        passkeys: app.gate.webauthn.is_some(),
    })
}

/// Username-less login does not return a per-user list. Settings also check the supplied name.
pub async fn discover(app: &State, state: Option<&str>, name: Option<String>) -> Result<Reply> {
    let name = match name {
        Some(raw) => {
            let name = match Gate::name(raw) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            Some(name)
        }
        None => None,
    };
    let destination = match Gate::destination(&app.pool, state, name).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    super::passkeys::discover(&app.gate, destination).await
}

/// The password and TOTP are always submitted together. There is no password-correct oracle.
pub async fn password(
    app: &State,
    state: Option<&str>,
    raw: String,
    input: Secret,
    code: Secret,
) -> Result<Reply> {
    let name = match Gate::name(raw) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let subject = app.gate.keys.subject(&name);
    match app.gate.budget.user(&subject) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let destination = match Gate::destination(&app.pool, state, Some(name)).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let found = match factors::lookup(&app.pool, subject).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let keys = app.gate.keys.clone();
    let result = password::work(&app.gate.budget, move || {
        let entered = match password::normalize(input.take()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let owner = match &found {
            Some(stored) => stored.user.handle,
            None => Uuid::nil(),
        };
        let upgrade = match password::verify(
            &keys,
            owner,
            &entered,
            found.as_ref().and_then(|s| s.verifier.as_deref()),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        drop(entered);
        let Some(stored) = found else {
            return Err(Error::Unauthorized);
        };
        let Some(seed) = stored.seed else {
            return Err(Error::Unauthorized);
        };
        let step = match otp::verify(&keys, owner, &seed, &code, Timestamp::now()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok((stored.user, step, upgrade))
    })
    .await;
    let (user, step, upgrade) = match result {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match factors::consume(&app.pool, user, step, upgrade).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    verified(app, destination, user).await
}

/// Strong authentication can grant one PKCE code or one settings change, never both.
pub async fn verified(app: &State, destination: Destination, user: Identity) -> Result<Reply> {
    let strong = Timestamp::now();
    match destination {
        Destination::Login(start) => app.gate.grant(start, user, None, strong).await,
        Destination::Settings(name) => {
            if app.gate.keys.subject(&name) != user.subject {
                return Err(Error::Unauthorized);
            }
            management::begin(
                app,
                Editor {
                    user,
                    name,
                    strong,
                    purpose: Purpose::Settings,
                },
            )
            .await
        }
    }
}

/// Restore access using the existing password and one backup code. Passkey-only accounts
/// or forgotten passwords require two distinct codes. Recovery never returns a session.
pub async fn recover(
    app: &State,
    raw: String,
    input: Option<Secret>,
    first: Secret,
    second: Option<Secret>,
) -> Result<Reply> {
    let name = match Gate::name(raw) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let subject = app.gate.keys.subject(&name);
    match app.gate.budget.user(&subject) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let mut found = match factors::lookup(&app.pool, subject).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let keys = app.gate.keys.clone();
    let owner = match &found {
        Some(stored) => stored.user.handle,
        None => Uuid::nil(),
    };
    let one = match codes::digest(&keys, owner, &first) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut digests = vec![one];
    match (input, second) {
        (Some(value), None) => {
            let blob = found.as_mut().and_then(|v| v.verifier.take());
            let result = password::work(&app.gate.budget, move || {
                let entered = match password::normalize(value.take()) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                password::verify(&keys, owner, &entered, blob.as_deref())
            })
            .await;
            if let Err(error) = result {
                return Err(error);
            }
        }
        (None, Some(other)) => {
            let two = match codes::digest(&keys, owner, &other) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if constant_time_eq::constant_time_eq(&one, &two) {
                return Err(Error::Unauthorized);
            }
            digests.push(two);
        }
        _ => return Err(Error::Unauthorized),
    }
    let Some(stored) = found else {
        return Err(Error::Unauthorized);
    };
    match factors::recover(&app.pool, stored.user, &digests).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    management::begin(
        app,
        Editor {
            user: stored.user,
            name,
            strong: Timestamp::now(),
            purpose: Purpose::Reset,
        },
    )
    .await
}
