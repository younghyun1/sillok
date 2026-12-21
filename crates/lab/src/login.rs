//! Drive the actual Rust account workflow over loopback using isolated synthetic credentials.
use crate::{Result, server::Lab};
use serde_json::{Value, json};
use sillok_link::{
    client::Relay,
    tls::{self, Mode},
};
use sillok_wire::{
    account::Session,
    authorization::{Pending, Start, Target, s256, secret, valid},
    device::Device,
};
use totp_rs::Totp;
use uuid::Uuid;
use zeroize::Zeroizing;

/// Kept only for revisiting the disposable account on another device.
pub struct Factor {
    name: String,
    password: Zeroizing<String>,
    totp: Totp,
}

/// Fail before any request if a non-loopback URL is supplied.
async fn step(relay: &Relay, client: &reqwest::Client, input: Value) -> Result<Value> {
    let address = relay.origin.as_str();
    if !address.starts_with("https://127.0.0.1:") && !address.starts_with("https://localhost:") {
        return Err(anyhow::anyhow!("expected disposable loopback service"));
    }
    let response = match client
        .post(relay.origin.api("auth/step"))
        .header("origin", relay.origin.as_str())
        .header("x-sillok-web", "2")
        .json(&input)
        .send()
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let output = match sillok_link::io::read(response, 65536).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(output)
}

/// Only the expected custom scheme, port-free callback, exact state and a one-use code are valid.
fn redirect(output: &Value, state: &str) -> Result<String> {
    let Some(raw) = output["redirect"].as_str() else {
        return Err(anyhow::anyhow!("missing authorization redirect"));
    };
    let url = match url::Url::parse(raw) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !raw.starts_with("sillok://account/callback?")
        || !url.query_pairs().any(|(k, v)| k == "state" && v == state)
    {
        return Err(anyhow::anyhow!("unbound authorization redirect"));
    }
    match url.query_pairs().find(|(k, v)| k == "code" && valid(v)) {
        Some((_, value)) => Ok(value.into_owned()),
        None => Err(anyhow::anyhow!("missing authorization code")),
    }
}

/// The three consecutive time steps in the accepted window exercise real replay prevention.
fn token(totp: &Totp, offset: i64) -> Result<String> {
    let now = match u64::try_from(jiff::Timestamp::now().as_second() + 30 * offset) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(totp.generate(now).to_string())
}

/// Enroll with a generated password, an authenticator code and explicit recovery proof.
pub async fn enroll(
    relay: &Relay,
    pem: &str,
    state: &str,
    subject: &str,
) -> Result<(String, Factor)> {
    let client = match tls::http(Mode::Strict, Some(pem.as_bytes())) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let name = format!("lab-{subject}");
    let pass = match secret() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let password = Zeroizing::new(pass);
    let methods = match step(
        relay,
        &client,
        json!({"action":"enroll","state":state,"name":name}),
    )
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let pair = match step(
        relay,
        &client,
        json!({"action":"set_password","ticket":methods["ticket"],"password":password.as_str()}),
    )
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(uri) = pair["uri"].as_str() else {
        return Err(anyhow::anyhow!("missing OTP provisioning"));
    };
    let totp = match Totp::from_url(uri) {
        Ok(totp) => totp,
        Err(_) => return Err(anyhow::anyhow!("invalid OTP provisioning")),
    };
    // The previous step must still be in range when the relay receives the proof.
    let remaining = 30 - jiff::Timestamp::now().as_second().rem_euclid(30);
    if remaining <= 2 {
        tokio::time::sleep(std::time::Duration::from_secs(remaining as u64)).await;
    }
    let otp = match token(&totp, -1) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let recovery = match step(
        relay,
        &client,
        json!({"action":"verify_otp","ticket":pair["ticket"],"otp":otp}),
    )
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(codes) = recovery["codes"].as_array() else {
        return Err(anyhow::anyhow!("no recovery codes"));
    };
    if codes.len() != 10 {
        return Err(anyhow::anyhow!("wrong recovery code count"));
    }
    let answer = match step(
        relay,
        &client,
        json!({"action":"save_codes","ticket":recovery["ticket"],"proof":codes.last()}),
    )
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let code = match redirect(&answer, state) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok((
        code,
        Factor {
            name,
            password,
            totp,
        },
    ))
}

impl Factor {
    /// One current code for the isolated browser fixture. Never send the TOTP seed to the UI.
    pub(crate) fn browser_login(&self) -> Result<(&str, &str, String)> {
        match token(&self.totp, 0) {
            Ok(otp) => Ok((&self.name, &self.password, otp)),
            Err(error) => Err(error),
        }
    }

    /// Re-enroll a different device under the same account. Replay the same OTP and require rejection.
    pub async fn sign_in(
        &self,
        lab: &Lab,
        actor: Uuid,
        device: &Device,
        offset: i64,
    ) -> Result<Session> {
        let pending = match Pending::new() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let start = Start {
            target: Target::Mobile,
            port: 0,
            state: pending.state.clone(),
            challenge: s256(&pending.verifier),
            enrollment: None,
        };
        let relay = &lab.relay;
        match relay.begin(&start).await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let client = match tls::http(Mode::Strict, Some(lab.pem.as_bytes())) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let otp = match token(&self.totp, offset) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let form = || json!({"action":"password","state":start.state,"name":self.name,"password":self.password.as_str(),"otp":otp});
        let answer = match step(relay, &client, form()).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let code = match redirect(&answer, &start.state) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if step(relay, &client, form()).await.is_ok() {
            return Err(anyhow::anyhow!("accepted a reused OTP"));
        }
        let request = match pending.finish(code, &start.state, device, actor, None) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let session = match relay.exchange(&request).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(session)
    }
}
