//! Bounded structured diagnostics shared by native executables. Audit records have separate storage.
#![forbid(unsafe_code)]

mod background;
mod fields;
mod health;
mod record;
mod sink;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod timing;
mod writer;

use background::{Driver, Queue};
use health::{CURRENT, Health};
pub use health::{Report, clear, snapshot};
use serde::Serialize;
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tracing::{Event, Subscriber, level_filters::LevelFilter};
use tracing_subscriber::{
    Layer,
    filter::Targets,
    layer::{Context, SubscriberExt},
    registry::LookupSpan,
};

pub const LOG_ENV: &str = "SILLOK_LOG";

/// Stream ownership follows the executable's protocol, never an environment variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Cli,
    Helper,
    Desktop,
    Relay,
    Maintenance,
    Mobile,
    Lab,
}

impl Role {
    /// Keep short-lived commands thread-free and bound the resident queue per process.
    fn capacity(self) -> usize {
        match self {
            Self::Relay => 256,
            Self::Desktop | Self::Helper => 64,
            Self::Mobile => 32,
            Self::Cli | Self::Lab | Self::Maintenance => 0,
        }
    }

    /// Restrict configuration to static targets and levels. Never match event contents.
    fn targets(self) -> Targets {
        if let Ok(value) = std::env::var(LOG_ENV)
            && !value.is_empty()
            && value.len() <= 2048
            && let Ok(filter) = value.parse::<Targets>()
        {
            return filter;
        }
        let defaults = Targets::new().with_default(LevelFilter::WARN);
        if self == Self::Lab {
            defaults
        } else {
            defaults.with_target("sillok", LevelFilter::INFO)
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot create log writer")]
    Spawn(#[from] std::io::Error),
    #[error("process already has a tracing subscriber")]
    Installed(#[from] tracing::subscriber::SetGlobalDefaultError),
    #[error("log writer stopped unexpectedly")]
    Stopped,
    #[error("log writer exceeded shutdown budget")]
    Timeout,
}

impl Error {
    /// Installing a second global subscriber can never succeed.
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Spawn(_))
    }
}

/// Hold until runtime teardown, including error returns. Disconnection drains the writer once.
#[must_use]
pub struct Guard(Option<Driver>);

impl Guard {
    /// Wait for queued records, unless a stalled sink exceeds the shutdown budget.
    pub fn finish(mut self) -> Result<(), Error> {
        self.close()
    }

    fn close(&mut self) -> Result<(), Error> {
        match self.0.take() {
            Some(driver) => driver.stop(Duration::from_millis(500)),
            None => Ok(()),
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        // Never retry a stalled sink during process teardown.
        match self.close() {
            Ok(()) | Err(_) => {}
        }
    }
}

struct Diagnostics {
    role: Role,
    health: Arc<Health>,
    queue: Option<Queue>,
}

impl<S> Layer<S> for Diagnostics
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        if let Some(queue) = &self.queue {
            queue.enqueue(&self.health, event, ctx);
            return;
        }
        let mut record = record::Record::new(self.role);
        if record.capture(event, ctx, self.health.generation.load(Ordering::Acquire)) {
            writer::direct(self.role, &self.health, &record);
        } else {
            self.health.dropped_size.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Install once, before launching worker tasks. Neither stdout IPC nor command results share logs.
pub fn start(role: Role) -> Result<Guard, Error> {
    let targets = role.targets();
    let enabled = targets
        .default_level()
        .is_some_and(|level| level != LevelFilter::OFF)
        || targets.iter().any(|(_, level)| level != LevelFilter::OFF);
    let capacity = if enabled { role.capacity() } else { 0 };
    let health = Arc::new(Health::new(
        capacity,
        matches!(role, Role::Helper | Role::Mobile),
    ));
    let (queue, guard) = if capacity == 0 {
        (None, Guard(None))
    } else {
        let (queue, driver) = match Queue::open(role, role, Arc::clone(&health)) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        (Some(queue), Guard(Some(driver)))
    };
    let layer = Diagnostics {
        role,
        health: Arc::clone(&health),
        queue,
    };
    let subscriber = tracing_subscriber::registry().with(targets).with(layer);
    match tracing::subscriber::set_global_default(subscriber) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match CURRENT.set(health) {
        Ok(()) => Ok(guard),
        Err(_) => Err(Error::Stopped),
    }
}

/// Avoid a second setup on legacy code paths reached from an existing runtime.
pub fn installed() -> bool {
    CURRENT.get().is_some()
}

/// Startup failures still get one structured event. The process may continue without a writer.
pub fn initialize(role: Role) -> Guard {
    match start(role) {
        Ok(value) => value,
        Err(error) => {
            let layer = Diagnostics {
                role: Role::Maintenance,
                health: Arc::new(Health::default()),
                queue: None,
            };
            let subscriber = tracing_subscriber::registry().with(layer);
            tracing::subscriber::with_default(subscriber, || {
                tracing::error!(kind=%error, retryable=error.is_retryable(), "Logging unavailable");
            });
            Guard(None)
        }
    }
}
