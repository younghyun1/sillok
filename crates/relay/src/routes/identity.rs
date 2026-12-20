//! Same-origin browser ceremonies. A signed device exchange remains necessary for sync.
use super::{access::Ceremony, input::Body};
use crate::{
    error::Result,
    identity::{
        credential::Change,
        login, management, passkeys,
        protocol::{Reply, Request},
    },
    service::context::State as App,
};
use axum::{
    Json,
    extract::{ConnectInfo, State},
};
use std::net::SocketAddr;

/// No form posts, bearer sessions or cross-origin credential requests. Ignore proxy address headers.
pub async fn step(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    _: Ceremony,
    Body(request, _): Body<Request, true>,
) -> Result<Json<Reply>> {
    let expensive = matches!(
        &request,
        Request::Password { .. }
            | Request::Recover { .. }
            | Request::SetPassword { .. }
            | Request::Authenticate { .. }
            | Request::Register { .. }
    );
    match app.gate.budget.source(peer.ip(), expensive) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let result = match request {
        Request::Open { state } => login::open(&app, state.as_deref()).await,
        Request::Enroll { state, name } => management::enroll(&app, &state, name).await,
        Request::Password {
            state,
            name,
            password,
            otp,
        } => login::password(&app, state.as_deref(), name, password, otp).await,
        Request::Discover { state, name } => login::discover(&app, state.as_deref(), name).await,
        Request::Recover {
            name,
            password,
            first,
            second,
        } => login::recover(&app, name, password, first, second).await,
        Request::SetPassword { ticket, password } => {
            management::password(&app, ticket, password).await
        }
        Request::VerifyOtp { ticket, otp } => management::confirm(&app, ticket, otp).await,
        Request::AddPasskey { ticket } => {
            let edit = match management::edit(&app.gate, ticket).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            passkeys::create(&app.gate, &app.store, edit).await
        }
        Request::Register { ticket, credential } => {
            passkeys::register(&app, ticket, credential).await
        }
        Request::Authenticate { ticket, credential } => {
            passkeys::authenticate(&app, ticket, credential).await
        }
        Request::SaveCodes { ticket, proof } => management::save(&app, ticket, proof).await,
        Request::RotateCodes { ticket } => management::change(&app, ticket, None).await,
        Request::RemovePasskey { ticket, id } => {
            management::change(&app, ticket, Some(Change::Remove(id))).await
        }
        Request::DisablePassword { ticket } => {
            management::change(&app, ticket, Some(Change::DisablePassword)).await
        }
        Request::SignOutAll { ticket } => {
            management::change(&app, ticket, Some(Change::EndSessions)).await
        }
    };
    match result {
        Ok(reply) => Ok(Json(reply)),
        Err(error) => Err(error),
    }
}
