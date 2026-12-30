//! Local one-request connections. Long waits hold no snapshot, database guard or content key.

#[cfg(windows)]
use super::pipe::{Listener, Stream};
use super::{
    api::{Reply, Request, locked},
    auth::Session,
    frame, socket,
};
use crate::{
    error::SillokError as Error,
    storage::path::remove_if_exists,
    vault::{credentials, files},
};
#[cfg(unix)]
use interprocess::local_socket::{Listener, Stream, prelude::*};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

/// A live process capability is independent of archive passwords.
pub struct Client {
    session: Session,
}

impl Client {
    /// Use the current profile marker, so a stale process cannot keep using a former session.
    pub fn open(path: &Path) -> Result<Self, Error> {
        let header = match credentials::read_header(path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Self::profile(header.profile)
    }

    /// Resolve a local activation without accepting any caller-controlled filesystem path.
    pub fn profile(profile: Uuid) -> Result<Self, Error> {
        let location = match socket::path(profile, false) {
            Ok(value) => value,
            Err(Error::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(locked());
            }
            Err(error) => return Err(error),
        };
        match files::header(&location) {
            Ok(session) => Ok(Self { session }),
            Err(Error::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => Err(locked()),
            Err(error) => Err(error),
        }
    }

    /// One explicit response. A timeout is never interpreted as a failed write.
    pub fn call(&self, request: &Request) -> Result<Reply, Error> {
        let (mut stream, exchange) = match socket::connect(
            &self.session,
            matches!(
                request,
                Request::Wait { .. } | Request::WaitVisible | Request::Network(_)
            ),
        ) {
            Ok(value) => value,
            Err(Error::Io(error))
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                ) =>
            {
                return Err(locked());
            }
            Err(error) => return Err(error),
        };
        match exchange.request.send(&mut stream, request, frame::INBOUND) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let response: Reply = match exchange.response.read(&mut stream, frame::OUTBOUND) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        response.checked()
    }
}

/// Resolve by store, independent of the current directory of the helper.
pub fn call(path: &Path, request: &Request) -> Result<Reply, Error> {
    let client = match Client::open(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    client.call(request)
}

/// Remove the rendezvous record before releasing ownership of the profile.
pub struct Registration {
    path: PathBuf,
}

impl Registration {
    /// The caller must retain the registration while the helper is unlocked.
    pub fn close(self) -> Result<(), Error> {
        remove_if_exists(&self.path)
    }
}

/// The listener can be dropped at shutdown without leaving a persistent credential.
pub struct Server {
    listener: Listener,
    session: Arc<Session>,
}

impl Server {
    /// Create a fresh socket before atomically replacing a stale marker.
    pub fn bind(profile: Uuid) -> Result<(Self, Registration), Error> {
        let path = match socket::path(profile, true) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let session = match Session::new() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let listener = match socket::bind(&session) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match files::write(&path, &session, true) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok((
            Self {
                listener,
                session: Arc::new(session),
            },
            Registration { path },
        ))
    }

    /// Separate accept from authentication so one slow sender cannot hold the storage owner.
    pub fn accept(&self) -> Result<Connection, Error> {
        let stream = match self.listener.accept() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Connection {
            stream,
            session: Arc::clone(&self.session),
        })
    }
}

/// At most one request is ever read on a connection.
pub struct Connection {
    stream: Stream,
    session: Arc<Session>,
}

impl Connection {
    /// Authenticate before allocating a frame. Hand the open socket to the reply owner.
    pub fn read(mut self) -> Result<(Request, Responder), Error> {
        #[cfg(unix)]
        match socket::check(&self.stream) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let exchange = match self.session.server(&mut self.stream) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let request = match exchange.request.read(&mut self.stream, frame::INBOUND) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok((request, Responder(self.stream, exchange.response)))
    }
}

/// A bounded number of these can subscribe to a generation.
pub struct Responder(Stream, super::protection::Direction);
impl Responder {
    /// Prune closed windows when a new subscriber arrives. No wakeups during idle.
    pub fn waiting(&self) -> bool {
        #[cfg(unix)]
        {
            use rustix::event::{PollFd, PollFlags, Timespec, poll};
            let Stream::UdSocket(socket) = &self.0;
            let mut descriptors = [PollFd::new(socket, PollFlags::IN)];
            match poll(
                &mut descriptors,
                Some(&Timespec {
                    tv_sec: 0,
                    tv_nsec: 0,
                }),
            ) {
                Ok(count) => count == 0,
                Err(error) => error == rustix::io::Errno::INTR,
            }
        }
        #[cfg(windows)]
        {
            self.0.waiting()
        }
    }

    /// The owner transfers this to an I/O worker before serialization.
    pub fn send(mut self, reply: &Reply) -> Result<(), Error> {
        self.1.send(&mut self.0, reply, frame::OUTBOUND)
    }
}

/// Allow creation-only fallback on a definitive lock response, never on ambiguous IPC failures.
pub fn submit(path: &Path, request: Request) -> Result<Reply, Error> {
    use crate::vault::{inbox, submissions::Submission};
    let locked = match call(path, &request) {
        Err(error) if matches!(error.code(), "vault_locked" | "screen_locked") => error,
        result => return result,
    };
    let result = match request {
        Request::Work(work) => super::work::queue(path, *work, locked),
        Request::Save { archive, mutations }
            if mutations.iter().all(|m| {
                matches!(m.change, sillok_core::task::Change::Save { base: None, .. })
            }) =>
        {
            match inbox::enqueue(
                path,
                Submission::Save(archive, mutations, jiff::Timestamp::now()),
            ) {
                Ok(()) => Ok(Reply::Queued),
                Err(error) => Err(error),
            }
        }
        _ => return Err(locked),
    };
    // Close the race with an unlock that swept the directory just before publication.
    if result.is_ok()
        && let Err(error) = call(path, &Request::DrainInbox)
    {
        tracing::debug!(code = error.code(), "Submission pending unlock");
    }
    result
}
