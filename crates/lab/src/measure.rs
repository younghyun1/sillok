//! Paired isolated client measurements. Every run has a new stream and authentication challenge.

use crate::isolated::child;
use crate::{
    Result, auth, metrics::Distribution, packet::Producer, resources::Sample, server::Lab,
};
use serde::{Deserialize, Serialize};
use sillok_core::policy::Scope;
use sillok_link::{client::Relay, live::Transport, origin::Origin, tls::Mode};
use sillok_wire::{
    box_key::Key,
    device::Device,
    membership::{Roster, Signed},
};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
pub(crate) struct Setup {
    origin: String,
    pem: String,
    token: String,
    quic: bool,
    samples: u8,
    idle: u16,
}

#[derive(Serialize)]
struct Report {
    transport: &'static str,
    idle_seconds: u16,
    retries: Vec<crate::connections::Retry>,
    quic_before: Option<crate::handshake::Metadata>,
    quic_after: Option<crate::handshake::Metadata>,
    before: Sample,
    after: Sample,
    burst_32_hint_us: Distribution,
    burst_32_verified_us: Distribution,
    reconnect_us: Distribution,
    current_heads_us: Distribution,
    upload_to_hint_us: Distribution,
    upload_to_verified_event_us: Distribution,
}

/// Run both clients sequentially so context switches and resident pages are process-local.
pub async fn run(
    lab: &Lab,
    samples: u8,
    idle: u16,
    reverse: bool,
    network: crate::path::Profile,
) -> Result<()> {
    let group = match auth::handshake(lab).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let code = match lab.bootstrap().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let device = match Device::generate(Uuid::now_v7()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (admin, _) =
        match auth::login(&lab.relay, &lab.pem, "a", Uuid::now_v7(), &device, code).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
    let user = lab.relay.user(&admin);
    let first = match user.invite_account(Some("lab-b")).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let second = match user.invite_account(Some("lab-c")).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut results = Vec::with_capacity(2);
    let mut clients = [(false, first), (true, second)];
    if reverse {
        clients.reverse();
    }
    for (quic, token) in clients {
        let setup = Setup {
            origin: lab.relay.origin.as_str().into(),
            pem: lab.pem.clone(),
            token,
            quic,
            samples,
            idle,
        };
        let report = match child(setup).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        results.push(report);
    }
    let comparison = serde_json::json!({"environment":"loopback","network":network,"hybrid_group":group,
        "classical_refused":true,"clients":results,"handoff":null,"isolated_energy":null});
    println!("{comparison}");
    Ok(())
}

/// Only the loopback harness may supply a client fixture.
pub async fn client() -> Result<()> {
    let setup = match crate::isolated::read().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !(1..=100).contains(&setup.samples) || setup.idle > 420 {
        return Err(anyhow::anyhow!("invalid measurement bounds"));
    }
    let origin = match Origin::parse(&setup.origin) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !origin.as_str().starts_with("https://127.0.0.1:") {
        return Err(anyhow::anyhow!("loopback required"));
    }
    let report = match observe(setup, origin).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let raw = match serde_json::to_string(&report) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    println!("{raw}");
    Ok(())
}

/// Recreate the entire connection pool for each reconnect and measure a separately warmed idle period.
async fn observe(setup: Setup, origin: Origin) -> Result<Report> {
    let transport = if setup.quic {
        Transport::Quic
    } else {
        Transport::Sse
    };
    let name = if setup.quic { "webtransport" } else { "sse" };
    let ca = Some(setup.pem.as_bytes());
    let relay = match Relay::new(origin.clone(), Mode::Strict, ca) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let signer = match Device::generate(Uuid::now_v7()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let account = Uuid::now_v7();
    let subject = if setup.quic { "c" } else { "b" };
    let (session, _) =
        match auth::login(&relay, &setup.pem, subject, account, &signer, setup.token).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
    let scope = Scope {
        archive: Uuid::now_v7(),
        stream: Uuid::now_v7(),
        epoch: 1,
    };
    let doc = match Signed::create(Roster::root(scope, account, &signer), &signer) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let user = relay.user(&session);
    match user.publish(&doc).await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    drop(doc);
    let heads = match user.heads().await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let [head] = heads.as_slice() else {
        return Err(anyhow::anyhow!("unexpected stream inventory"));
    };
    let key = match Key::random() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut producer = Producer {
        signer,
        account,
        scope,
        key,
        cursor: head.cursor,
    };
    drop(relay);
    let (mut setup_us, mut read_us, mut hint_us, mut apply_us) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut attempts = crate::connections::Attempts::default();
    for index in 0..setup.samples {
        // Leave room for warm-up and idle feeds under the service's per-device subscription budget.
        if index > 0 && index % 20 == 0 {
            tokio::time::sleep(Duration::from_secs(61)).await;
        }
        let t = Instant::now();
        let relay = match Relay::new(origin.clone(), Mode::Strict, ca) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let user = relay.user(&session);
        let mut live = match attempts.subscribe(&user, transport, index).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        setup_us.push(t.elapsed().as_micros() as u64);
        let heads = match user.heads().await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !matches!(heads.as_slice(),[head] if head.cursor==producer.cursor) {
            return Err(anyhow::anyhow!("stale reconnect"));
        }
        read_us.push(t.elapsed().as_micros() as u64);
        let (hint, apply) = match producer.round(&user, &mut live).await {
            Ok(value) => value,
            Err(error) => {
                return Err(error.context(format!("{name} sample {} transfer", index + 1)));
            }
        };
        hint_us.push(hint);
        apply_us.push(apply);
    }
    let relay = match Relay::new(origin, Mode::Strict, ca) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    // Deliberately exercise refresh before the long idle sample, outside the timed reconnect loop.
    let proof = match sillok_wire::authorization::Renew::create(&producer.signer, &session.refresh)
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let session = match relay.renew(&proof).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let user = relay.user(&session);
    let mut live = match user.subscribe(transport).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    tokio::time::sleep(Duration::from_secs(2)).await;
    let quic_before = match crate::handshake::metadata(&live) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let before = Sample::capture();
    if setup.idle > 0
        && tokio::time::timeout(Duration::from_secs(u64::from(setup.idle)), live.receive())
            .await
            .is_ok()
    {
        return Err(anyhow::anyhow!("live connection changed while idle"));
    }
    let after = Sample::capture();
    let quic_after = match crate::handshake::metadata(&live) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (mut burst_hint, mut burst_verified) = (Vec::new(), Vec::new());
    for _ in 0..setup.samples {
        let (hint, verified) = match producer.batch(&user, &mut live, 32).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        burst_hint.push(hint);
        burst_verified.push(verified);
    }
    drop(live);
    match user.logout().await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(Report {
        transport: name,
        idle_seconds: setup.idle,
        retries: attempts.retries,
        before,
        after,
        quic_before,
        quic_after,
        burst_32_hint_us: Distribution::report(burst_hint),
        burst_32_verified_us: Distribution::report(burst_verified),
        reconnect_us: Distribution::report(setup_us),
        current_heads_us: Distribution::report(read_us),
        upload_to_hint_us: Distribution::report(hint_us),
        upload_to_verified_event_us: Distribution::report(apply_us),
    })
}
