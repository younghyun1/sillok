//! Resolve only explicit storage policies. Bad configuration must never change transport security.
use crate::{
    cache::policy::Cache,
    error::{Error, Result},
    identity::secrets::Keys,
};
use sillok_link::origin::Origin;
use std::{env, time::Duration};

/// Reject typos and excessive capacities before allocating a pool.
pub(crate) fn number(name: &'static str, default: usize, min: usize, max: usize) -> Result<usize> {
    let raw = match env::var(name) {
        Ok(text) => text,
        Err(env::VarError::NotPresent) => return Ok(default),
        Err(_) => return Err(Error::Config),
    };
    match raw.parse::<usize>() {
        Ok(value) if (min..=max).contains(&value) => Ok(value),
        _ => {
            tracing::error!(env_key = name, "Invalid storage setting");
            Err(Error::Config)
        }
    }
}

/// Keep durable-only deployments free of cache credentials and background work.
pub(super) fn load(keys: &Keys, origin: &Origin) -> Result<Cache> {
    let (local, shared) = match env::var("SILLOK_PAGE_STORE").as_deref() {
        Ok("postgres") => return Ok(Cache::default()),
        Ok("memory") | Err(env::VarError::NotPresent) => (true, false),
        Ok("valkey") => (false, true),
        Ok("tiered") => (true, true),
        _ => return Err(Error::Config),
    };
    let seconds = match number("SILLOK_PAGE_TTL_SECONDS", 120, 1, 3600) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let ttl = Duration::from_secs(seconds as u64);
    let cache = if local {
        let mib = match number("SILLOK_PAGE_MEMORY_MIB", 16, 1, 256) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match Cache::memory(mib, ttl) {
            Ok(cache) => cache,
            Err(error) => return Err(error),
        }
    } else {
        Cache::default()
    };
    if !shared {
        return Ok(cache);
    }
    #[cfg(feature = "valkey")]
    {
        let shared = match crate::cache::valkey::Shared::load(keys, origin, ttl) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(cache.with_valkey(shared))
    }
    #[cfg(not(feature = "valkey"))]
    {
        let _ = (keys, origin);
        tracing::error!("Valkey support was not compiled into this relay");
        Err(Error::Config)
    }
}
