//! Small bounded blocking pools isolate local readers and writers from the scheduling thread.

use super::event::{Event, Inbox, Replies};
use sillok::{
    error::SillokError as Error,
    local::api::Reply,
    local::channel::{Connection, Responder, Server},
};
use std::thread;

/// Accepting never holds a database guard. Disconnect overflow callers, who can retry with the same IDs.
pub fn start(server: Server, inbox: Inbox) -> Result<Replies, Error> {
    let (incoming, readers) = crossbeam_channel::bounded::<Connection>(12);
    let (writer, outgoing) = crossbeam_channel::bounded::<(Responder, Reply)>(16);
    for _ in 0..2 {
        let queue = readers.clone();
        let path = inbox.clone();
        let reader = move || {
            for connection in queue {
                match connection.read() {
                    Ok((request, response)) => {
                        if path
                            .send(Event::Local(Box::new(request), response))
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(error) => tracing::debug!(code = error.code(), "Rejected local session"),
                }
            }
        };
        match thread::Builder::new()
            .name("session-requests".into())
            .spawn(reader)
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let responses = outgoing.clone();
        let send = move || {
            for (stream, value) in responses {
                if let Err(error) = stream.send(&value) {
                    tracing::debug!(code = error.code(), "Response receiver disconnected");
                }
            }
        };
        match thread::Builder::new()
            .name("session-replies".into())
            .spawn(send)
        {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let accept = move || loop {
        match server.accept() {
            Ok(value) => {
                if incoming.try_send(value).is_err() {
                    tracing::debug!("Local input queue full");
                }
            }
            Err(error) => {
                tracing::warn!(code = error.code(), "Local listener stopped");
                if inbox.send(Event::Quit).is_err() {
                    tracing::debug!("Storage already closed");
                }
                break;
            }
        }
    };
    match thread::Builder::new()
        .name("session-accept".into())
        .spawn(accept)
    {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(writer)
}
