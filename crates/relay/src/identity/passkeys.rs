//! User-verified WebAuthn registration and discoverable sign-in with one-use challenges.
use super::{
    credential::{Factor, KeyRecord, Secret},
    gate::Gate,
    protocol::Reply,
    tickets::{Destination, Editor, Purpose, Ticket},
};
use crate::{
    database::{connect::Pool, factors},
    error::{Error, Result},
    service::context::State,
};
use uuid::Uuid;
use webauthn_rs::prelude::{Passkey, PublicKeyCredential, RegisterPublicKeyCredential, Webauthn};
use webauthn_rs_proto::ResidentKeyRequirement;
use zeroize::Zeroizing;

/// WebAuthn stores registrations and signature counters on the server. Browsers see public options.
fn relying_party(gate: &Gate) -> Result<&Webauthn> {
    match &gate.webauthn {
        Some(value) => Ok(value),
        None => Err(Error::Config),
    }
}

/// A unique index prevents any credential from being attached to two accounts.
fn digest(gate: &Gate, raw: &[u8]) -> [u8; 32] {
    gate.keys.digest("public-key", Uuid::nil(), raw)
}

/// Reject malformed storage before processing an assertion.
fn decode(gate: &Gate, owner: Uuid, sealed: &[u8]) -> Result<Passkey> {
    let bytes = match gate.keys.open(owner, "passkey", sealed) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match serde_json::from_slice(&bytes) {
        Ok(key) => Ok(key),
        Err(_) => Err(Error::Unauthorized),
    }
}

/// Seal the verified key record including the latest counter and authenticator backup state.
fn encode(gate: &Gate, owner: Uuid, key: &Passkey) -> Result<Vec<u8>> {
    let bytes = match serde_json::to_vec(key) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    gate.keys.wrap(owner, "passkey", &Zeroizing::new(bytes))
}

/// Request resident keys for username-free login. User verification is required by the passkey API.
pub async fn create(gate: &Gate, pool: &Pool, edit: Editor) -> Result<Reply> {
    let rp = match relying_party(gate) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut excluded = Vec::new();
    if matches!(edit.purpose, Purpose::Settings) {
        let existing = match factors::existing_keys(pool, edit.user).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if existing.len() >= 8 {
            return Err(Error::Quota);
        }
        for sealed in existing {
            let key = match decode(gate, edit.user.handle, &sealed) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            excluded.push(key.cred_id().to_vec());
        }
    }
    let name = edit.name.as_ref();
    let (mut request, state) =
        match rp.start_passkey_registration(edit.user.handle, name, name, Some(excluded)) {
            Ok(value) => value,
            Err(_) => return Err(Error::Invalid),
        };
    let Some(selection) = request.public_key.authenticator_selection.as_mut() else {
        return Err(Error::Config);
    };
    selection.require_resident_key = true;
    selection.resident_key = Some(ResidentKeyRequirement::Required);
    let options = match serde_json::to_value(request.public_key) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let ticket = match gate
        .tickets
        .issue(Ticket::Register(edit, Box::new(state)))
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Reply::Create { ticket, options })
}

/// Never persist browser-supplied public-key bytes before verifying the complete registration.
pub async fn register(
    app: &State,
    ticket: Secret,
    credential: Box<RegisterPublicKeyCredential>,
) -> Result<Reply> {
    let active = match app.gate.tickets.take(&ticket.0).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Ticket::Register(edit, state) = active else {
        return Err(Error::Unauthorized);
    };
    match Gate::fresh(edit.strong) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let service = app.clone();
    let handle = edit.user.handle;
    let result = tokio::task::spawn_blocking(move || {
        let rp = match relying_party(&service.gate) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let key = match rp.finish_passkey_registration(&credential, &state) {
            Ok(value) => value,
            Err(_) => return Err(Error::Unauthorized),
        };
        let sealed = match encode(&service.gate, handle, &key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let digest = digest(&service.gate, key.cred_id());
        Ok(KeyRecord { digest, sealed })
    })
    .await;
    let record = match result {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => return Err(error),
        Err(_) => return Err(Error::Unavailable),
    };
    super::management::verified(app, edit, Factor::Passkey(record)).await
}

/// Never enumerate accounts by returning per-username credential IDs.
pub async fn discover(gate: &Gate, destination: Destination) -> Result<Reply> {
    let rp = match relying_party(gate) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (request, state) = match rp.start_discoverable_authentication() {
        Ok(value) => value,
        Err(_) => return Err(Error::Invalid),
    };
    let options = match serde_json::to_value(request.public_key) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let ticket = match gate
        .tickets
        .issue(Ticket::Login(destination, Box::new(state)))
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(Reply::Sign { ticket, options })
}

/// A user handle locates the credential only. The signature, RP ID, origin and UV flag authorize its use.
pub async fn authenticate(
    app: &State,
    ticket: Secret,
    credential: Box<PublicKeyCredential>,
) -> Result<Reply> {
    let active = match app.gate.tickets.take(&ticket.0).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Ticket::Login(destination, state) = active else {
        return Err(Error::Unauthorized);
    };
    let rp = match relying_party(&app.gate) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (handle, raw) = match rp.identify_discoverable_authentication(&credential) {
        Ok(value) => value,
        Err(_) => return Err(Error::Unauthorized),
    };
    let (user, id, original) = match factors::key(&app.pool, handle, &digest(&app.gate, raw)).await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match app.gate.budget.user(&user.subject) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let service = app.clone();
    let result = tokio::task::spawn_blocking(move || {
        let mut key = match decode(&service.gate, handle, &original) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let rp = match relying_party(&service.gate) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let proof = match rp.finish_discoverable_authentication_v2(&credential, *state, &key) {
            Ok(value) if value.user_verified() => value,
            _ => return Err(Error::Unauthorized),
        };
        match key.update_credential(&proof) {
            Some(true) => {
                let sealed = match encode(&service.gate, handle, &key) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(Some((original, sealed)))
            }
            Some(false) => Ok(None),
            None => Err(Error::Unauthorized),
        }
    })
    .await;
    match result {
        Ok(Ok(Some((old, new)))) => match factors::update_key(&app.pool, id, old, new).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        },
        Ok(Ok(None)) => {}
        Ok(Err(error)) => return Err(error),
        Err(_) => return Err(Error::Unavailable),
    }
    super::login::verified(app, destination, user).await
}
