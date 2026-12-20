//! Authenticated opt-in and removal. Registration is never implicit in sign-in.

use crate::service::limit::Traffic;
use crate::{
    error::{Error, Result},
    repository::{push::Endpoints, session::Principal},
    routes::input::Body,
    service::context::State as App,
};
use axum::{Json, extract::State};
use sillok_wire::push::Registration;

pub async fn capabilities(
    State(app): State<App>,
    _: Principal,
) -> Result<Json<sillok_wire::push::Capabilities>> {
    let caps = match &app.push {
        Some(bridge) => sillok_wire::push::Capabilities {
            apns: bridge.capabilities.apns,
            fcm: bridge.capabilities.fcm,
            web: bridge.capabilities.web.clone(),
        },
        None => Default::default(),
    };
    Ok(Json(caps))
}

pub async fn register(
    State(app): State<App>,
    actor: Principal,
    Body(value, _): Body<Option<Registration>, true>,
) -> Result<Json<()>> {
    if !app.limits.allow(Traffic::Push, actor.device) {
        return Err(Error::Busy);
    }
    let key = match &app.push {
        Some(bridge) => {
            if value.as_ref().is_some_and(|v| !bridge.accepts(v)) {
                return Err(Error::Invalid);
            }
            Some(bridge.key.as_ref())
        }
        None if value.is_none() => None,
        None => return Err(Error::Unavailable),
    };
    match app.store.register(actor, key, value).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(Json(()))
}
