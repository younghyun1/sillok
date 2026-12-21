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

#[cfg(test)]
mod tests {
    use super::{Clock, Duration, Error, Event, Instant};
    use crate::queue;
    use sillok_link::Error as Link;
    use tokio::time::{advance, timeout};

    /// Repeated connection failures must neither delay fallback nor start a periodic Git poll.
    #[tokio::test(start_paused = true)]
    async fn git_fallback_keeps_the_first_deadline_and_rearms_on_edits() {
        let (sender, mut receiver) = queue::channel();
        let mut clock = Clock::default();
        let offline = Error::Link(Link::Offline);
        let start = Instant::now();
        clock.failed(&offline);
        let mut live = None;
        let mut login = None;
        let first = timeout(Duration::from_secs(61), async {
            loop {
                match clock.next(&mut receiver, &mut live, &mut login, true).await {
                    Event::Drive => clock.failed(&offline),
                    event => return event,
                }
            }
        })
        .await;
        assert!(matches!(first, Ok(Event::Git)));
        assert!(start.elapsed() >= Duration::from_secs(60));
        assert!(start.elapsed() < Duration::from_secs(61));
        assert!(clock.failures > 1);

        // The worker consumes the deadline when it hands the job to the Git queue.
        clock.fallback = None;
        clock.failed(&offline);
        assert!(clock.fallback.is_none());
        sender.dirty(false);
        let edit = timeout(
            Duration::from_millis(50),
            clock.next(&mut receiver, &mut live, &mut login, true),
        )
        .await;
        assert!(matches!(edit, Ok(Event::Git)));
    }

    /// An earlier outage cannot authorize a mirror exchange after the service responds.
    #[tokio::test(start_paused = true)]
    async fn git_fallback_cancels_on_trust_authentication_or_service_errors() {
        for failure in [
            Error::Link(Link::Trust),
            Error::Link(Link::Authentication),
            Error::Link(Link::Revoked),
            Error::Link(Link::Integrity),
            Error::Link(Link::Rejected(429)),
            Error::Link(Link::Rejected(503)),
            Error::Integrity,
            Error::Login,
        ] {
            let mut clock = Clock::default();
            clock.failed(&Error::Link(Link::Offline));
            advance(Duration::from_secs(59)).await;
            assert!(clock.fallback.is_some());
            clock.failed(&failure);
            assert!(clock.offline.is_none());
            assert!(clock.fallback.is_none());
            clock.failed(&Error::Link(Link::Offline));
            assert_eq!(
                clock.fallback,
                Some(Instant::now() + Duration::from_secs(60))
            );
        }
    }
}
