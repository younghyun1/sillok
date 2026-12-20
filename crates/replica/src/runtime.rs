//! One subscription and one pending login. Timers are absent until a concrete deadline exists.

use crate::{
    error::{Error, Result},
    queue::{Message, Receiver, Wake},
    session::{Active, Login},
};
use sillok_link::live::Live;
use sillok_wire::transfer::Notice;
use tokio::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct Clock {
    pub due: Option<Instant>,
    pub refresh: Option<Instant>,
    pub failures: u8,
    pub offline: Option<Instant>,
    pub fallback: Option<Instant>,
    pub paused: bool,
    last: Wake,
}

pub(crate) enum Event {
    Request(Message),
    Login(Result<()>),
    Hint(Result<Notice>),
    Drive,
    Renew,
    Shutdown,
    Git,
}

impl Clock {
    /// Combine edits within 250 ms without pushing a due deadline further into the future.
    fn wake(&mut self, wake: Wake, connected: bool) {
        if !self.paused && connected {
            if wake.resume != self.last.resume {
                self.due = Some(Instant::now());
            } else if self.failures == 0 && wake.dirty != self.last.dirty {
                if wake.urgent != self.last.urgent {
                    self.due = Some(Instant::now());
                } else {
                    self.due
                        .get_or_insert_with(|| Instant::now() + Duration::from_millis(250));
                }
            }
        }
        if let Some(offline) = self.offline
            && wake.dirty != self.last.dirty
            && self.fallback.is_none()
        {
            self.fallback = Some((offline + Duration::from_secs(60)).max(Instant::now()));
        }
        self.last = wake;
    }

    pub fn ready(&mut self, active: &Active) {
        self.refresh = Some(active.renewal());
        self.failures = 0;
        self.offline = None;
        self.fallback = None;
        self.paused = false;
    }

    /// Jitter transient failures. Authorization and integrity errors require an explicit user action.
    pub fn failed(&mut self, error: &Error) {
        self.due = None;
        self.refresh = None;
        self.paused = !error.is_retryable();
        if error.offline() {
            let at = *self.offline.get_or_insert_with(Instant::now);
            if self.fallback.is_none() && at.elapsed() < Duration::from_secs(60) {
                self.fallback = Some(at + Duration::from_secs(60));
            }
        } else {
            self.offline = None;
            self.fallback = None;
        }
        if self.paused {
            return;
        }
        let delay = if error.code() == "rate_limit" {
            60_000
        } else {
            1_000u64 << self.failures.min(9)
        };
        let sample = match getrandom::u32() {
            Ok(value) => value % 401,
            Err(_) => 200,
        };
        let millis = (delay * (800 + u64::from(sample)) / 1000).clamp(1000, 300_000);
        self.failures = self.failures.saturating_add(1);
        self.due = Some(Instant::now() + Duration::from_millis(millis));
    }

    /// All receiving futures preserve partial frames when interrupted by a higher-priority command.
    pub async fn next(
        &mut self,
        queue: &mut Receiver,
        live: &mut Option<Live>,
        login: &mut Option<Login>,
        connected: bool,
    ) -> Event {
        loop {
            tokio::select! {
                command=queue.commands.recv()=>return match command{
                    Some(value)=>Event::Request(value),
                    None=>Event::Shutdown,
                },
                result=authorize(login)=>return Event::Login(result),
                hint=hint(live)=>return Event::Hint(hint),
                change=queue.wake.changed()=>{
                    if change.is_err(){return Event::Shutdown;}
                    self.wake(*queue.wake.borrow_and_update(),connected);
                }
                _=wait(self.refresh)=>return Event::Renew,
                _=wait(self.due)=>return Event::Drive,
                _=wait(self.fallback)=>return Event::Git,
            }
        }
    }
}

async fn wait(deadline: Option<Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

async fn authorize(login: &mut Option<Login>) -> Result<()> {
    match login {
        Some(task) => task.await,
        None => std::future::pending().await,
    }
}

async fn hint(live: &mut Option<Live>) -> Result<Notice> {
    match live {
        Some(stream) => match stream.receive().await {
            Ok(value) => Ok(value),
            Err(error) => Err(error.into()),
        },
        None => std::future::pending().await,
    }
}
/// Bounded stream hints coalesce during a burst of peer acknowledgements.
#[derive(Default)]
pub(crate) enum Receipts {
    All,
    #[default]
    None,
    Streams(std::collections::BTreeSet<uuid::Uuid>),
}

impl Receipts {
    /// Fall back to a single complete refresh if a server sends more than the profile limit.
    pub fn invalidate(&mut self, id: uuid::Uuid) {
        match self {
            Self::All => {}
            Self::None => *self = Self::Streams([id].into()),
            Self::Streams(ids) if ids.len() < 256 => {
                ids.insert(id);
            }
            Self::Streams(_) => *self = Self::All,
        }
    }

    /// Only a stream with changed status needs a new summary.
    pub fn needs(&self, id: uuid::Uuid) -> bool {
        match self {
            Self::All => true,
            Self::None => false,
            Self::Streams(ids) => ids.contains(&id),
        }
    }
}
