//! Authenticated HTTP/2 event streams. Hints never replace durable cursors.

use crate::service::limit::Traffic;
use crate::{
    error::{Error, Result},
    repository::{directory::Memberships, session::Principal},
    service::context::{State as App, Wake},
};
use axum::{
    extract::State,
    http::{HeaderValue, Version},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
};
use jiff::Timestamp;
use sillok_wire::transfer::Notice;
use std::{collections::BTreeSet, convert::Infallible};
use tokio::{
    sync::{OwnedSemaphorePermit, broadcast},
    time::{self, Duration, Instant},
};
use uuid::Uuid;

/// Shared by HTTP/2 and the optional QUIC endpoint. Lag forces a fresh authorization check.
pub struct Feed {
    _permit: OwnedSemaphorePermit,
    app: App,
    actor: Principal,
    events: broadcast::Receiver<Wake>,
    known: BTreeSet<Uuid>,
    deadline: Instant,
    ready: bool,
    closed: bool,
}

impl Feed {
    /// Listen before reading heads so changes racing with the first page cannot disappear.
    pub async fn open(app: App, actor: Principal) -> Result<Self> {
        if !app.limits.allow(Traffic::Feed, actor.device) {
            return Err(Error::Busy);
        }
        let permit = match app.sockets.clone().try_acquire_owned() {
            Ok(value) => value,
            Err(_) => return Err(Error::Busy),
        };
        let events = app.hints.subscribe();
        let heads = match app.store.heads(actor, None).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let known = heads.into_iter().map(|head| head.scope.stream).collect();
        let ttl = actor
            .expires
            .as_millisecond()
            .saturating_sub(Timestamp::now().as_millisecond())
            .max(0);
        Ok(Self {
            _permit: permit,
            app,
            actor,
            events,
            known,
            deadline: Instant::now() + Duration::from_millis(ttl as u64),
            ready: false,
            closed: false,
        })
    }

    /// Only identifiers and high-water marks cross this channel. Database reads occur on changes.
    pub async fn next(&mut self) -> Option<Notice> {
        if self.closed {
            return None;
        }
        if !self.ready {
            self.ready = true;
            return Some(Notice::Ready);
        }
        let notice = match time::timeout_at(self.deadline, self.change()).await {
            Ok(value) => value,
            Err(_) => Notice::Expired,
        };
        self.closed = !matches!(notice, Notice::Changed(_) | Notice::Applied(_));
        Some(notice)
    }

    /// A slow client drops the bounded receiver and resumes from the last local transaction.
    async fn change(&mut self) -> Notice {
        loop {
            match self.events.recv().await {
                Ok(Wake::Change(hint)) if self.known.contains(&hint.stream) => {
                    let current = self.app.store.heads(self.actor, Some(hint.stream)).await;
                    return match current {
                        Ok(heads) if heads.first().is_some_and(|h| h.accepted) => {
                            Notice::Changed(hint)
                        }
                        _ => Notice::Reconcile,
                    };
                }
                Ok(Wake::Applied { stream, source })
                    if source != self.actor.device && self.known.contains(&stream) =>
                {
                    return match self.app.store.heads(self.actor, Some(stream)).await {
                        Ok(heads) if heads.first().is_some_and(|h| h.accepted) => {
                            Notice::Applied(stream)
                        }
                        _ => Notice::Reconcile,
                    };
                }
                Ok(Wake::Roster(stream)) if self.known.contains(&stream) => {
                    return Notice::Reconcile;
                }
                Ok(Wake::Device(device)) if device == self.actor.device => {
                    return Notice::Reconcile;
                }
                Ok(Wake::Account(account)) if account == self.actor.account => {
                    return Notice::Expired;
                }
                Ok(Wake::Session(login)) if login == self.actor.login => return Notice::Expired,
                Ok(Wake::All) | Err(_) => return Notice::Reconcile,
                _ => {}
            }
        }
    }
}

/// Use SSE comments to keep reverse proxies from silently dropping an otherwise idle stream.
pub async fn subscribe(
    State(app): State<App>,
    actor: Principal,
    version: Version,
) -> Result<Response> {
    if version != Version::HTTP_2 {
        return Err(Error::Invalid);
    }
    let feed = match Feed::open(app, actor).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let stream = futures_util::stream::unfold(feed, |mut feed| async move {
        let notice = match feed.next().await {
            Some(value) => value,
            None => return None,
        };
        let event = match Event::default().json_data(notice) {
            Ok(value) => value,
            Err(_) => return None,
        };
        Some((Ok::<_, Infallible>(event), feed))
    });
    let mut response = Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(40)))
        .into_response();
    response
        .headers_mut()
        .insert("x-accel-buffering", HeaderValue::from_static("no"));
    Ok(response)
}
