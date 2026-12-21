//! Pair a real browser with a synthetic native vault on the disposable loopback relay.
use crate::{Result, installation::Installation, server::Lab};
use sillok::local::network::{Control, Response};
use sillok_core::policy::{History, Role};
use sillok_wire::pairing::{Approval, Recipient};
use std::{
    io::{IsTerminal, Write},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use uuid::Uuid;

/// Normal previews retain the one-time enrollment command. Pairing requires test-runner pipes.
pub async fn preview(lab: &Lab, rows: Option<u32>) -> Result<()> {
    let token = match lab.bootstrap().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(rows) = rows else {
        println!(
            "{}\nDisposable enrollment code {token}",
            lab.relay.origin.as_str()
        );
        return std::future::pending().await;
    };
    if std::io::stdin().is_terminal() || std::io::stdout().is_terminal() {
        return Err(anyhow::anyhow!(
            "the archive fixture requires anonymous pipes"
        ));
    }
    // Retain recent GUI tasks above a deep migrated hierarchy in the same stream.
    let legacy = rows.saturating_sub((rows / 100).max(16));
    let app = match Installation::with_history(lab, "archive", token, false, legacy).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let result = run(lab, &app, rows, rows - legacy).await;
    match app.host.close().await {
        Ok(()) => result,
        Err(error) if result.is_ok() => Err(error.into()),
        Err(_) => result,
    }
}

/// Flush exactly one protocol record. No test credential is written to a log or returned by HTTP.
fn send(value: &impl serde::Serialize) -> Result<()> {
    let mut writer = std::io::stdout().lock();
    match serde_json::to_writer(&mut writer, value) {
        Ok(()) => {}
        Err(error) => return Err(error.into()),
    }
    match writeln!(writer).and_then(|_| writer.flush()) {
        Ok(()) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Limit both the command size and the lifetime of an abandoned trial.
async fn line(input: &mut BufReader<tokio::io::Stdin>) -> Result<String> {
    let mut raw = String::new();
    let mut source = input.take(256);
    let read = tokio::time::timeout(Duration::from_secs(900), source.read_line(&mut raw)).await;
    match read {
        Ok(Ok(_)) if raw.ends_with('\n') => {
            raw.pop();
            Ok(raw)
        }
        _ => Err(anyhow::anyhow!("browser fixture stopped")),
    }
}

/// Return the same public confirmation code as the desktop after a verified grant.
async fn invite(app: &Installation, archive: Uuid, target: &Recipient<'_>) -> Result<String> {
    let grant = Control::Invite {
        archive,
        address: target.address,
        fingerprint: target.fingerprint.to_owned(),
        role: Role::Owner,
        history: History::Full,
    };
    let (scope, pin) = match app.control(grant).await {
        Ok(Response::Published { scope, pin }) => (scope, pin),
        Ok(_) => return Err(anyhow::anyhow!("missing invitation")),
        Err(error) => return Err(error),
    };
    // The directory commit can reach the sender after the relay publishes its receipt.
    if let Err(error) = app.caught_up(archive, scope.epoch, 0).await {
        return Err(error);
    }
    // An owner reopening Settings must be able to reproduce the grant from local metadata.
    let stored = app
        .client
        .store
        .call(move |vault| {
            let connections = match vault.connections() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match vault.peers(archive) {
                Ok(peers) => Ok((connections, peers)),
                Err(error) => Err(error),
            }
        })
        .await;
    let (info, peers) = match stored {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let Some(dest) = info.archives.iter().find(|a| a.scope == scope) else {
        return Err(anyhow::anyhow!("missing local archive"));
    };
    if dest.service.is_none()
        || dest.devices >= peers.len() as i64
        || !peers
            .iter()
            .any(|p| p.issued == Some(scope.epoch) && p.fingerprint == info.fingerprint)
        || dest.pin != pin
        || info.fingerprint != app.fingerprint
    {
        return Err(anyhow::anyhow!(
            "local verification code cannot be recovered"
        ));
    }
    Ok(Approval {
        stream: dest.scope.stream,
        issuer: &info.fingerprint,
        pin: &dest.pin,
    }
    .code())
}

async fn run(lab: &Lab, app: &Installation, rows: u32, recent: u32) -> Result<()> {
    let (work, personal) = match app
        .client
        .store
        .call(move |v| crate::fixtures::archive(v, recent))
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for archive in [work, personal] {
        match app.control(Control::Publish { archive }).await {
            Ok(Response::Published { .. }) => {}
            Ok(_) => return Err(anyhow::anyhow!("missing published archive")),
            Err(error) => return Err(error),
        }
    }
    let ready = app
        .until_for(
            "initial archive upload",
            Duration::from_secs(260),
            move |vault| {
                let info = match vault.connections() {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Ok(info.archives.iter().any(|d| {
                    d.scope.archive == work && d.queued == 0 && d.acknowledged >= i64::from(rows)
                }))
            },
        )
        .await;
    if let Err(error) = ready {
        return Err(error);
    }
    if let Err(error) = send(&lab.relay.origin.as_str()) {
        return Err(error);
    }
    let mut input = BufReader::new(tokio::io::stdin());
    match line(&mut input).await {
        Ok(cmd) if cmd == "login" => {}
        _ => return Err(anyhow::anyhow!("expected browser login")),
    }
    let login = match app.factor.browser_login() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if let Err(error) = send(&login) {
        return Err(error);
    }
    drop(login);
    let raw = match line(&mut input).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let target = match Recipient::parse(&raw) {
        Ok(value)
            if value.address.account == app.address.account
                && value.address.device != app.address.device =>
        {
            value
        }
        _ => return Err(anyhow::anyhow!("unexpected browser address")),
    };
    let personal_code = match invite(app, personal, &target).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let work_code = match invite(app, work, &target).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if let Err(error) = send(&(work_code, personal_code)) {
        return Err(error);
    }
    match line(&mut input).await {
        Ok(cmd) if cmd == "done" => {}
        _ => return Err(anyhow::anyhow!("browser import interrupted")),
    }
    app.until("peer receipts", move |v| {
        let info = match v.connections() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(info.archives.len() == 2
            && info
                .archives
                .iter()
                .all(|d| d.devices == 2 && d.applied == 2))
    })
    .await
}
