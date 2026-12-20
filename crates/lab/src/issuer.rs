//! Disposable loopback issuer. Only synthetic browser identities exist in the lab.

use axum::{
    Form, Json, Router,
    extract::{Query, State},
    http::StatusCode,
    response::Redirect,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

/// Use a real issuer path so the production canonical URL checks apply.
pub const REALM: &str = "/realms/sillok";

/// A fixed issuer response deliberately omits real authenticator interaction.
pub fn routes(issuer: String) -> Router {
    Router::new()
        .route("/protocol/openid-connect/auth", get(authorize))
        .route("/protocol/openid-connect/token", post(token))
        .route(
            "/protocol/openid-connect/token/introspect",
            post(introspect),
        )
        .with_state(issuer)
}

#[derive(Deserialize)]
struct Challenge {
    state: String,
    redirect_uri: String,
    code_challenge: String,
}

async fn authorize(
    State(issuer): State<String>,
    Query(challenge): Query<Challenge>,
) -> Result<Redirect, StatusCode> {
    let expected = format!("{issuer}/v2/auth/callback");
    if expected != challenge.redirect_uri {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut url = match Url::parse(&expected) {
        Ok(v) => v,
        Err(_) => return Err(StatusCode::BAD_REQUEST),
    };
    url.query_pairs_mut()
        .append_pair("state", &challenge.state)
        .append_pair("code", &format!("browser.{}", challenge.code_challenge))
        .append_pair("iss", &format!("{issuer}{REALM}"));
    Ok(Redirect::to(url.as_str()))
}

#[derive(Deserialize)]
struct Code {
    code: String,
    code_verifier: String,
}

async fn token(Form(code): Form<Code>) -> Result<Json<Value>, StatusCode> {
    let Some((subject, challenge)) = code.code.split_once('.') else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    if sillok_wire::authorization::s256(&code.code_verifier) != challenge
        || !matches!(subject, "a" | "b" | "c" | "weak" | "browser")
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(Json(json!({"access_token":subject})))
}

#[derive(Deserialize)]
struct Token {
    token: String,
}

async fn introspect(State(issuer): State<String>, Form(token): Form<Token>) -> Json<Value> {
    let at = jiff::Timestamp::now().as_second();
    let acr = if token.token == "weak" { "1" } else { "2" };
    Json(
        json!({"active":true,"iss":format!("{issuer}{REALM}"),"sub":token.token,"client_id":"sillok-lab","acr":acr,"auth_time":at,"exp":at+120} ),
    )
}
