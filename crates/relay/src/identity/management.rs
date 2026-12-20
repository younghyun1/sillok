//! Account settings changes require a freshly verified, single-use editor.
use super::{
    codes,
    credential::{Bundle, Change, Factor, Identity, Secret},
    gate::Gate,
    otp, password,
    protocol::{Mode, Reply},
    tickets::{Editor, Purpose, Ticket},
};
use crate::{
    error::{Error, Result},
    repository::auth::{Factors, Logins},
    service::context::{State, Wake},
};
use jiff::Timestamp;
use uuid::Uuid;

/// The invitation digest only authorizes setup. Its original secret must still arrive in the signed exchange.
pub async fn enroll(app: &State, state: &str, name: String) -> Result<Reply> {
    let start = match app.store.challenge(state, false).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(invitation) = &start.enrollment else {
        return Err(Error::Unauthorized);
    };
    let name = match Gate::name(name) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let subject = app.gate.keys.subject(&name);
    match app.gate.budget.user(&subject) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match app.store.eligible(invitation, &subject).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let user = Identity {
        subject,
        handle: Uuid::now_v7(),
        version: 1,
    };
    begin(
        app,
        Editor {
            user,
            name,
            strong: Timestamp::now(),
            purpose: Purpose::Enroll(start),
        },
    )
    .await
}

/// A signup or recovery may only set a new login method. Existing credentials stay hidden.
pub async fn begin(app: &State, editor: Editor) -> Result<Reply> {
    let (mode, methods) = match &editor.purpose {
        Purpose::Enroll(_) => (Mode::Enroll, None),
        Purpose::Reset => (Mode::Reset, None),
        Purpose::Settings => {
            let available = match app.store.methods(editor.user).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            (Mode::Settings, Some(available))
        }
    };
    let ticket = match app.gate.tickets.issue(Ticket::Manage(editor)).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Reply::Methods {
        ticket,
        mode,
        methods,
    })
}

/// A ticket is consumed before changing credentials. Failed proofs cannot be replayed.
pub async fn edit(gate: &Gate, ticket: Secret) -> Result<Editor> {
    let active = match gate.tickets.take(&ticket.0).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Ticket::Manage(editor) = active else {
        return Err(Error::Unauthorized);
    };
    match Gate::fresh(editor.strong) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(editor)
}

/// A password and new TOTP seed are staged together and only accepted after a valid code.
pub async fn password(app: &State, ticket: Secret, input: Secret) -> Result<Reply> {
    let editor = match edit(&app.gate, ticket).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let keys = app.gate.keys.clone();
    let result = password::work(&app.gate.budget, move || {
        let value = match password::normalize(input.take()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let handle = editor.user.handle;
        let verifier = match password::create(&keys, handle, &editor.name, &value) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        drop(value);
        let setup = match otp::enroll(&keys, handle, &editor.name, verifier) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok((editor, setup))
    })
    .await;
    let (editor, pair) = match result {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let ticket = match app
        .gate
        .tickets
        .issue(Ticket::Password(editor, pair.pending))
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Reply::Pair {
        ticket,
        key: pair.key,
        uri: pair.uri,
        width: pair.width,
        pixels: pair.pixels,
    })
}

/// The original pairing is single-use. An unsuccessful code cannot be retried against the same seed.
pub async fn confirm(app: &State, ticket: Secret, otp: Secret) -> Result<Reply> {
    let active = match app.gate.tickets.take(&ticket.0).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Ticket::Password(editor, pending) = active else {
        return Err(Error::Unauthorized);
    };
    match Gate::fresh(editor.strong) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let pair = match otp::finish(&app.gate.keys, editor.user.handle, pending, &otp) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    verified(app, editor, Factor::Password(pair)).await
}

/// Set up recovery on first use and reset. Adding an authenticator preserves existing recovery codes.
pub async fn verified(app: &State, editor: Editor, factor: Factor) -> Result<Reply> {
    if matches!(editor.purpose, Purpose::Settings) {
        return apply(app, editor.user, Change::Add(factor)).await;
    }
    prepare(&app.gate, editor, Some(factor)).await
}

/// Account recovery codes never unlock local archives.
async fn prepare(gate: &Gate, editor: Editor, factor: Option<Factor>) -> Result<Reply> {
    let (codes, hashes) = match codes::generate(&gate.keys, editor.user.handle) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let ticket = match gate
        .tickets
        .issue(Ticket::Codes(editor, factor, hashes))
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Reply::Codes { ticket, codes })
}

/// Require a copy of the final code before replacing any working factor or issuing an exchange grant.
pub async fn save(app: &State, ticket: Secret, proof: Secret) -> Result<Reply> {
    let active = match app.gate.tickets.take(&ticket.0).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Ticket::Codes(editor, factor, codes) = active else {
        return Err(Error::Unauthorized);
    };
    match Gate::fresh(editor.strong) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let confirmed = match codes::digest(&app.gate.keys, editor.user.handle, &proof) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !matches!(codes.last(),Some(expected) if constant_time_eq::constant_time_eq(expected,&confirmed))
    {
        return Err(Error::Unauthorized);
    }
    match (editor.purpose, factor) {
        (Purpose::Enroll(start), Some(factor)) => {
            app.gate
                .grant(
                    start,
                    editor.user,
                    Some(Bundle { factor, codes }),
                    editor.strong,
                )
                .await
        }
        (Purpose::Reset, Some(factor)) => {
            apply(app, editor.user, Change::Reset(Bundle { factor, codes })).await
        }
        (Purpose::Settings, None) => apply(app, editor.user, Change::Rotate(codes)).await,
        _ => Err(Error::Unauthorized),
    }
}

/// Only an authenticated owner can remove a factor, end sessions or rotate backup codes.
pub async fn change(app: &State, ticket: Secret, change: Option<Change>) -> Result<Reply> {
    let editor = match edit(&app.gate, ticket).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !matches!(editor.purpose, Purpose::Settings) {
        return Err(Error::Unauthorized);
    }
    match change {
        Some(change) => apply(app, editor.user, change).await,
        None => prepare(&app.gate, editor, None).await,
    }
}

/// End active streams after the database revocation commits.
async fn apply(app: &State, user: Identity, change: Change) -> Result<Reply> {
    app.publish(move |service| async move {
        let account = match service.store.change(user, change).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        service.signal(Wake::Account(account));
        Ok(Reply::Changed)
    })
    .await
}
