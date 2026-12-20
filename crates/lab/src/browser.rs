//! Local-only Playwright fixture. The browser receives ciphertext, never the signing or archive keys.
use crate::{Result, auth, packet::Producer, server::Lab};
use sillok_core::policy::Scope;
use sillok_wire::{
    box_key::Key,
    device::Device,
    membership::{Roster, Signed},
    transfer::Upload,
};
use std::io::{IsTerminal, Write};
use tokio::io::AsyncReadExt;
use uuid::Uuid;

#[derive(serde::Serialize)]
struct Trial<'a> {
    origin: &'a str,
    certificate: &'a [u8],
    session: &'a str,
    stream: Uuid,
    generation: Uuid,
    uploads: Vec<Upload>,
}

/// Use a separate cluster for each channel so browser connection reuse never crosses trials.
pub async fn run(lab: &Lab, samples: u8) -> Result<()> {
    if std::io::stdin().is_terminal() || std::io::stdout().is_terminal() {
        return Err(anyhow::anyhow!(
            "run this fixture using the browser transport test with anonymous pipes"
        ));
    }
    let token = match lab.bootstrap().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let signer = match Device::generate(Uuid::now_v7()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let account = Uuid::now_v7();
    let (session, _) = match auth::login(&lab.relay, &lab.pem, "a", account, &signer, token).await {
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
    let user = lab.relay.user(&session);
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
        return Err(anyhow::anyhow!("missing synthetic browser stream"));
    };
    let key = match Key::random() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let producer = Producer {
        signer,
        account,
        scope,
        key,
        cursor: head.cursor,
    };
    let mut uploads = Vec::with_capacity(samples.into());
    for _ in 0..samples {
        let (_, upload) = match producer.prepare(1) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        uploads.push(upload);
    }
    let trial = Trial {
        origin: lab.relay.origin.as_str(),
        certificate: &lab.cert,
        session: &session.access,
        stream: scope.stream,
        generation: head.cursor.generation,
        uploads,
    };
    {
        let mut out = std::io::stdout().lock();
        match serde_json::to_writer(&mut out, &trial) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match writeln!(out) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        match out.flush() {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    drop(trial);
    let mut input = tokio::io::stdin();
    let finished = tokio::time::timeout(std::time::Duration::from_secs(880), input.read_u8()).await;
    if !matches!(finished, Ok(Ok(b'1'))) {
        return Err(anyhow::anyhow!("browser trial stopped"));
    }
    let heads = match user.heads().await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !matches!(heads.as_slice(),[item] if item.cursor.position==i64::from(samples)) {
        return Err(anyhow::anyhow!("browser missed a durable write"));
    }
    match user.logout().await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
