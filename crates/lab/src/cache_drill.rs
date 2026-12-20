//! Verify recovery against a fresh permission snapshot and an empty restarted Valkey.
use crate::metrics::Distribution;
use crate::{Result, server::Lab, valkey::Instance};
use serde_json::{Value, json};
use sillok_link::client::User;
use sillok_wire::transfer::Range;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// With staggered deadlines, a shared hit must promote the page back into the local cache.
/// Once both timers have elapsed only PostgreSQL can serve it.
pub async fn expiry(
    lab: &Lab,
    user: &User<'_>,
    stream: Uuid,
    range: Range,
    ttl: Duration,
    tiered: bool,
) -> Result<()> {
    if tiered {
        let start = match lab.pages() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        tokio::time::sleep(ttl + Duration::from_millis(100)).await;
        let shared = match user.page(stream, range).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let promoted = match user.page(stream, range).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let after = match lab.pages() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if shared.head != promoted.head
            || Some(promoted.head) != range.through
            || shared.entries.len() != 1
            || promoted.entries.len() != 1
            || after.loads != start.loads
            || after.valkey_hits != start.valkey_hits + 1
            || after.memory_hits != start.memory_hits + 1
            || after.failures != start.failures
        {
            return Err(anyhow::anyhow!(
                "expected a shared hit followed by a local hit {after:?}"
            ));
        }
    }
    let before = match lab.pages() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    tokio::time::sleep(ttl + Duration::from_millis(100)).await;
    let actual = match user.page(stream, range).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let after = match lab.pages() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if Some(actual.head) != range.through
        || actual.entries.len() != 1
        || after.loads != before.loads + 1
        || after.failures != before.failures
        || after.memory_hits != before.memory_hits
        || after.valkey_hits != before.valkey_hits
    {
        return Err(anyhow::anyhow!(
            "an expired page did not refill from PostgreSQL"
        ));
    }
    Ok(())
}

/// The live channel fails once. A distinct request during the cooldown must bypass it.
/// Next force a new socket, read back exactly the new page and check the correct hit counter.
pub async fn restart(
    lab: &Lab,
    user: &User<'_>,
    stream: Uuid,
    old: Range,
    head: i64,
    mut instance: Instance,
) -> Result<()> {
    let before = match lab.pages() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut instance = match tokio::task::spawn_blocking(move || {
        instance.stop();
        instance
    })
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let page = match user
        .page(
            stream,
            Range {
                through: None,
                ..old
            },
        )
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if page.head != head || page.entries.is_empty() {
        return Err(anyhow::anyhow!("cache outage changed the head"));
    }
    drop(page);
    let paused = match user
        .page(
            stream,
            Range {
                through: Some(2),
                ..old
            },
        )
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let outage = match lab.pages() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if paused.head != 2
        || paused.entries.len() != 2
        || outage.failures != before.failures + 1
        || outage.loads != before.loads + 2
        || outage.bypasses <= before.bypasses
    {
        return Err(anyhow::anyhow!(
            "expected one failure then a bypass {outage:?}"
        ));
    }
    let restarted = match tokio::task::spawn_blocking(move || {
        let result = instance.launch();
        (instance, result)
    })
    .await
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (instance, result) = restarted;
    match result {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let range = Range {
        through: Some(3),
        ..old
    };
    let first = match user.page(stream, range).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let second = match user.page(stream, range).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let recovered = match lab.pages() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let first_bytes = match serde_json::to_vec(&first) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let second_bytes = match serde_json::to_vec(&second) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if first.head != 3
        || first.entries.len() != 3
        || first_bytes != second_bytes
        || recovered.loads != outage.loads + 1
        || recovered.valkey_writes != outage.valkey_writes + 1
        || recovered.failures != outage.failures
        || recovered.memory_hits + recovered.valkey_hits
            != outage.memory_hits + outage.valkey_hits + 1
    {
        return Err(anyhow::anyhow!(
            "expected an exact refill after reconnect {recovered:?}"
        ));
    }
    match tokio::task::spawn_blocking(move || drop(instance)).await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Pre-warm the same proof and its exact requested range, then verify every response.
pub async fn repeat(
    user: &User<'_>,
    stream: Uuid,
    range: Range,
    count: usize,
    n: u16,
) -> Result<Value> {
    let first = Instant::now();
    let page = match user.page(stream, range).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let cold = first.elapsed().as_micros() as u64;
    if page.entries.len() != count {
        return Err(anyhow::anyhow!("unexpected row count"));
    }
    let expected = match user.codec().delivery(&page) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut timings = Vec::with_capacity(n.into());
    for _ in 0..n {
        let start = Instant::now();
        let actual = match user.page(stream, range).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        timings.push(start.elapsed().as_micros() as u64);
        let bytes = match user.codec().delivery(&actual) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if expected != bytes {
            return Err(anyhow::anyhow!("cached response differs from the original"));
        }
    }
    Ok(
        json!({"events":count,"bytes":expected.len(),"cold_us":cold,"warm_us":Distribution::report(timings)}),
    )
}
