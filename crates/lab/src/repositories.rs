//! Compare storage adapters over the same strict HTTPS path and signed upload workload.
use crate::{Result, auth, metrics::Distribution, packet::Producer, server::Lab, valkey::Instance};
use anyhow::Context;
use serde_json::{Value, json};
use sillok_core::policy::Scope;
use sillok_link::{client::User, tls::Mode};
use sillok_relay::cache::{policy::Cache, valkey::Shared};
use sillok_wire::{
    box_key::Key,
    device::Device,
    membership::{Roster, Signed},
    transfer::Range,
};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(clap::ValueEnum, Copy, Clone, Debug)]
enum Storage {
    Postgres,
    Memory,
    Valkey,
    Tiered,
}

#[derive(clap::Args)]
pub struct Options {
    #[arg(long, value_enum)]
    storage: Storage,
    #[arg(long,default_value_t=100,value_parser=clap::value_parser!(u16).range(20..=400))]
    samples: u16,
}

/// Pre-warm the same proof and its exact requested range, then verify every response.
async fn repeat(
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
    let expected = match serde_json::to_vec(&page) {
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
        let bytes = match serde_json::to_vec(&actual) {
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

/// Every request passes through the real repository and middleware. No provider account is used.
async fn measure(lab: &Lab, options: &Options, fixture: Option<Instance>) -> Result<Value> {
    let token = match lab.bootstrap().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let signer = match Device::generate(Uuid::now_v7()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let account = Uuid::now_v7();
    let (session, _) =
        match auth::login(&lab.relay, &lab.pem, "repository", account, &signer, token).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
    let user = lab.relay.user(&session);
    let scope = Scope {
        archive: Uuid::now_v7(),
        stream: Uuid::now_v7(),
        epoch: 1,
    };
    let doc = match Signed::create(Roster::root(scope, account, &signer), &signer) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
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
    let mut times = Vec::new();
    for count in [1, 32, 128] {
        let (_, request) = match producer.prepare(count) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let accepted = match user.upload(&request).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let range = Range {
            generation: head.cursor.generation,
            after: producer.cursor.position,
            through: Some(accepted.cursor.position),
        };
        let result = match repeat(&user, scope.stream, range, count, options.samples).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        times.push(result);
        producer.cursor = accepted.cursor;
    }
    let before = match lab.pages() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let expected = u64::from(options.samples) * 3;
    let good = match options.storage {
        Storage::Postgres => before.loads == expected + 3,
        Storage::Memory | Storage::Tiered => before.memory_hits == expected,
        Storage::Valkey => before.valkey_hits == expected,
    };
    if !good || before.failures != 0 {
        return Err(anyhow::anyhow!(
            "storage counters disagree with workload {before:?}"
        ));
    }
    let mut range = Range {
        generation: head.cursor.generation,
        after: 0,
        through: Some(1),
    };
    let old = range;
    range.generation = Uuid::now_v7();
    if user.page(scope.stream, range).await.is_ok() {
        return Err(anyhow::anyhow!("wrong generation accepted"));
    }
    range.generation = head.cursor.generation;
    range.through = Some(producer.cursor.position + 1);
    if user.page(scope.stream, range).await.is_ok() {
        return Err(anyhow::anyhow!("uncommitted cursor accepted"));
    }
    let old_page = match user.page(scope.stream, old).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if old_page.head != 1 || old_page.entries.len() != 1 {
        return Err(anyhow::anyhow!("pinned head altered by a later upload"));
    }
    if let Some(instance) = fixture {
        match tokio::task::spawn_blocking(move || drop(instance)).await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let range = Range {
            through: None,
            ..old
        };
        let current = match user.page(scope.stream, range).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if current.head != producer.cursor.position || current.entries.is_empty() {
            return Err(anyhow::anyhow!("cache outage changed the head"));
        }
        let after = match lab.pages() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if after.failures == 0 || after.loads <= before.loads {
            return Err(anyhow::anyhow!("expected a live failover"));
        }
    }
    match user.logout().await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    if user.page(scope.stream, old).await.is_ok() {
        return Err(anyhow::anyhow!("cached response after logout"));
    }
    let after = match lab.pages() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(
        json!({"storage":format!("{:?}",options.storage),"workloads":times,"measured":before,"final":after,"logout_rejected":true}),
    )
}

/// Keep control of the child process in the measurement so it can exercise a live outage.
pub async fn run(options: &Options) -> Result<()> {
    let mut fixture = match options.storage {
        Storage::Valkey | Storage::Tiered => {
            let instance = match tokio::task::spawn_blocking(Instance::start).await {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let instance = match instance.context("starting isolated Valkey") {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            Some(instance)
        }
        _ => None,
    };
    let ttl = Duration::from_secs(120);
    let setup = |keys: &sillok_relay::identity::secrets::Keys,
                 origin: &sillok_link::origin::Origin|
     -> Result<Cache> {
        let cache = match options.storage {
            Storage::Postgres | Storage::Valkey => Cache::default(),
            Storage::Memory | Storage::Tiered => match Cache::memory(16, ttl) {
                Ok(cache) => cache,
                Err(error) => return Err(error.into()),
            },
        };
        match fixture.as_mut() {
            Some(instance) => {
                let password = std::mem::take(&mut instance.password);
                let remote = match Shared::unix(
                    instance.socket.clone(),
                    "sillok".into(),
                    password,
                    keys,
                    origin,
                    ttl,
                ) {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                Ok(cache.with_valkey(remote))
            }
            None => Ok(cache),
        }
    };
    let lab = match Lab::with_cache(None, false, Mode::Strict, setup).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let result = tokio::select! {
        result=measure(&lab,options,fixture)=>result,
        _=tokio::signal::ctrl_c()=>Err(anyhow::anyhow!("interrupted repository measurement")),
    };
    let closed = lab.shutdown().await;
    match (result, closed) {
        (Err(error), _) | (_, Err(error)) => Err(error),
        (Ok(result), Ok(())) => {
            println!("{result}");
            Ok(())
        }
    }
}
