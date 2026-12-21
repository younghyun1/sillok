//! Native action and cancellation timing through an isolated Linux session.
use crate::{
    Result,
    metrics::Distribution,
    participants::{self, Participant},
    path::Profile,
    routine,
    server::Lab,
};
use jiff::{SignedDuration, Timestamp};
use serde_json::json;
use sillok::local::api::{Reply, Request};
use sillok_core::{action::Outcome, client::Ref};
use uuid::Uuid;

#[derive(clap::Args)]
pub struct Options {
    #[arg(long,default_value_t=20,value_parser=clap::value_parser!(u8).range(1..=100))]
    samples: u8,
    #[arg(long)]
    quic: bool,
    /// Route native users over the socket, preserving the separate browser origin.
    #[arg(long,conflicts_with_all=["quic", "rtt_ms", "loss_per_mille"])]
    pub socket: bool,
    #[command(flatten)]
    pub network: Profile,
}

/// No actual GUI, no notification outside either synthetic D-Bus session.
/// Start before the action is committed to give a conservative upper bound.
pub async fn run(lab: &Lab, options: Options) -> Result<()> {
    let Options {
        samples,
        quic,
        socket,
        network,
    } = options;
    let archive = match participants::prepare(lab, quic).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let home = lab.cluster.path();
    let (owner, guest) = tokio::join!(
        Participant::start(home, "a", socket),
        Participant::start(home, "b", socket)
    );
    let mut a = match owner {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut b = match guest {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut delivery = Vec::with_capacity(samples.into());
    let mut remote = Vec::with_capacity(samples.into());
    let mut seen = Vec::with_capacity(samples.into());
    for i in 1..=samples {
        let trial = sample(&mut a, &mut b, archive, quic, socket, i == 1).await;
        match trial {
            Ok((wake, elapsed, key)) => {
                delivery.push(wake);
                remote.push(elapsed);
                seen.push(key);
            }
            Err(error) => {
                tracing::error!(sample=i,error=%error,"Notification sample failed");
                return Err(error);
            }
        }
    }
    // Audit actual history after the timing loop. A stale second button
    // activation must not create another outcome on either client.
    for key in seen {
        let owner = match history(&a, key).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let guest = match history(&b, key).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if owner != guest {
            return Err(anyhow::anyhow!("notification histories differ"));
        }
    }
    let (owner, guest) = tokio::join!(a.confirm(archive), b.confirm(archive));
    let position = match (owner, guest) {
        (Ok(a), Ok(b)) if a == b => a,
        (Err(error), _) | (_, Err(error)) => return Err(error),
        _ => return Err(anyhow::anyhow!("different final receipt positions")),
    };
    match a.stop().await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match b.stop().await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let report = json!({"live":if quic{"quic"}else{"sse"},"unix_socket":socket,"path":network,
        "snooze_due_to_notify_us":Distribution::report(delivery),
        "button_to_peer_close_us":Distribution::report(remote),"identical_histories":samples,"both_acknowledged":position,"screen_privacy":true});
    println!("{report}");
    Ok(())
}

/// A self-only snooze moves one notification. Completion must cancel the
/// opposing helper's original OS handle even though that device never snoozed.
async fn sample(
    a: &mut Participant,
    b: &mut Participant,
    archive: Uuid,
    quic: bool,
    socket: bool,
    privacy: bool,
) -> Result<(u64, u64, Ref)> {
    let (save, key, occurrence) = match routine::schedule(archive) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match a.call(save).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let (first, _) = match a.bus.submitted().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (peer, _) = match b.bus.submitted().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match a.transport(quic, socket).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match b.transport(quic, socket).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let until = match Timestamp::now().checked_add(SignedDuration::from_millis(500)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let request = Request::Act {
        id: Uuid::now_v7(),
        occasion: Box::new(occurrence),
        outcome: Outcome::Snooze { until },
        supersedes: None,
    };
    match a.call(request).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match a.bus.removed(first).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let (id, submitted) = match a.bus.submitted().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    // Deadlines have millisecond storage precision.
    let delay = submitted.as_microsecond() - until.as_millisecond() * 1000;
    if delay < 0 {
        return Err(anyhow::anyhow!("premature delivery"));
    }
    if privacy {
        match crate::screens::lock(a).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let started = match a.bus.done(id).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match a.bus.removed(id).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let cancelled = match b.bus.removed(peer).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some(latency) = cancelled.checked_duration_since(started) else {
        return Err(anyhow::anyhow!("remote snooze cancelled the peer"));
    };
    match a.bus.done(id).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    if privacy {
        match crate::screens::unlock(a).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let elapsed = match u64::try_from(latency.as_micros()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok((delay as u64, elapsed, key))
}

/// Count one and only one completed operation. Compare the signed operation IDs as well.
async fn history(participant: &Participant, key: Ref) -> Result<Uuid> {
    let result = match participant
        .call(Request::History {
            key,
            before: None,
            limit: None,
        })
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Reply::History(events) = result else {
        return Err(anyhow::anyhow!("missing history"));
    };
    let mut done = events
        .iter()
        .filter(|(_, e)| e.label == "Done" && !e.conflict);
    let Some((_, entry)) = done.next() else {
        return Err(anyhow::anyhow!("missing completion"));
    };
    if events.len() != 5 || done.next().is_some() {
        return Err(anyhow::anyhow!("duplicate notification outcome"));
    }
    Ok(entry.id)
}
