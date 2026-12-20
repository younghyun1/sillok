//! Force a transport cancellation while a disposable PostgreSQL head is locked.
//! Observe delivery over both protocols before retrying the exact signed payload.

use crate::{Result, server::Lab};
use sillok_link::{
    Error,
    live::{Live, Transport},
};
use sillok_wire::{account::Session, authorization::Renew, device::Device, transfer::Notice};
use std::time::Duration;

/// A stuck authorization or notification must fail the drill instead of extending the login lease.
async fn receive(channel: &mut Live) -> Result<Notice> {
    match tokio::time::timeout(Duration::from_secs(5), channel.receive()).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(error.into()),
        Err(error) => Err(error.into()),
    }
}

/// Even a previously idle bearer loses both live channels when its old renewal is reused.
pub(crate) async fn replay(lab: &Lab, device: &Device, session: &Session) -> Result<()> {
    let proof = match Renew::create(device, &session.refresh) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let current = match lab.relay.renew(&proof).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let user = lab.relay.user(&current);
    let mut sse = match user.subscribe(Transport::Sse).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut quic = match user.subscribe(Transport::Quic).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !matches!(lab.relay.renew(&proof).await, Err(Error::Authentication)) {
        return Err(anyhow::anyhow!(
            "expected rejection of the previous renewal"
        ));
    }
    for feed in [&mut sse, &mut quic] {
        let notice = match receive(feed).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !matches!(notice, Notice::Expired) {
            return Err(anyhow::anyhow!(
                "renewal replay left a live client subscribed"
            ));
        }
    }
    if !matches!(user.heads().await, Err(Error::Authentication)) {
        return Err(anyhow::anyhow!("renewal replay left current access usable"));
    }
    Ok(())
}

/// Keep polling the HTTP request until the server has admitted the signed upload.
#[cfg(unix)]
async fn admitted(lab: &Lab, free: usize) -> Result<()> {
    let wait = async {
        loop {
            let available = match lab.verification_slots() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if available < free {
                return Result::Ok(());
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    match tokio::time::timeout(Duration::from_secs(2), wait).await {
        Ok(value) => value,
        Err(error) => Err(error.into()),
    }
}

/// Verify the live hint for exactly one newly assigned operation.
#[cfg(unix)]
async fn next(feed: &mut Live, producer: &crate::packet::Producer) -> Result<()> {
    let notice = match receive(feed).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !matches!(notice,Notice::Changed(hint)
        if hint.stream==producer.scope.stream && hint.head.generation==producer.cursor.generation &&
           hint.head.position==producer.cursor.position+1)
    {
        return Err(anyhow::anyhow!(
            "missing, duplicated or misordered upload hint"
        ));
    }
    Ok(())
}

/// Neither the response nor a retry is allowed to drive publication of the original change.
#[cfg(unix)]
pub(crate) async fn upload(
    lab: &Lab,
    producer: &mut crate::packet::Producer,
    session: &Session,
) -> Result<()> {
    use diesel_async::AsyncConnection;
    use sillok_relay::database::{connect::acquire, scope::principal};

    let user = lab.relay.user(session);
    let mut sse = match user.subscribe(Transport::Sse).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut quic = match user.subscribe(Transport::Quic).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (events, request) = match producer.prepare(1) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut conn = match acquire(&lab.pool).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let actor = match principal(
        &mut conn,
        *blake3::hash(session.access.as_bytes()).as_bytes(),
    )
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let blocked = conn
        .transaction(async |tx| {
            match actor.lock(tx, producer.scope.stream).await {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            let free = match lab.verification_slots() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            tokio::select! {
                _ = user.upload(&request) => {
                    return Err(anyhow::anyhow!("upload finished while stream was locked"));
                },
                result = admitted(lab, free) => match result {
                    Ok(()) => {},
                    Err(error) => return Err(error),
                },
            }
            // The reset and this read use the same HTTP/2 connection. Let the server observe the reset.
            match user.heads().await {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            let remaining = match lab.verification_slots() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if remaining >= free {
                return Err(anyhow::anyhow!("reset cancelled the publication worker"));
            }
            Result::Ok(())
        })
        .await;
    drop(conn);
    match blocked {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match next(&mut sse, producer).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match next(&mut quic, producer).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let retry = match user.upload(&request).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if retry.cursor.position != producer.cursor.position + 1
        || !matches!((events.as_slice(),retry.receipts.as_slice()),
        ([event],[receipt]) if receipt.operation==event.id && receipt.position==retry.cursor.position)
    {
        return Err(anyhow::anyhow!("upload retry assigned another position"));
    }
    producer.cursor = retry.cursor;
    // A second write is a deterministic ordering barrier for any duplicate hint.
    let (_, another) = match producer.prepare(1) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let last = match user.upload(&another).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match next(&mut sse, producer).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match next(&mut quic, producer).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    producer.cursor = last.cursor;
    Ok(())
}
