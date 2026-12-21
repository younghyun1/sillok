//! The generation subscription can outlive a view without leaking a slot on the helper.
use sillok::{
    local::{
        api::{Reply, Request},
        auth::Session,
        channel::{Client, Server},
        frame, socket,
    },
    vault::files,
};
use std::{
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Exercise the actual listener, including the pathname permission step on macOS.
#[cfg(unix)]
#[test]
fn published_helper_endpoint_is_private_and_removed_on_drop() -> Result<()> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    let id = Uuid::new_v4();
    let (server, registration) = match Server::bind(id) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let marker = match socket::path(id, false) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let session = match files::header::<Session>(&marker) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let endpoint = marker.with_file_name(session.instance.simple().to_string());
    let directory = match marker.parent() {
        Some(value) => value,
        None => return Err("missing session directory".into()),
    };
    for path in [directory, &marker, &endpoint] {
        let metadata = match path.symlink_metadata() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert_eq!(metadata.uid(), rustix::process::geteuid().as_raw());
        assert_eq!(metadata.mode() & 0o077, 0);
        if path == endpoint {
            assert!(metadata.file_type().is_socket());
            assert_eq!(metadata.mode() & 0o777, 0o600);
        }
    }
    match registration.close() {
        Ok(()) => {}
        Err(error) => return Err(error.into()),
    }
    drop(server);
    assert!(!marker.exists() && !endpoint.exists());
    Ok(())
}

/// An extra request or a disconnected window can never hold a subscription indefinitely.
#[test]
fn closing_a_view_releases_its_generation_slot() -> Result<()> {
    let id = Uuid::new_v4();
    let server = match Server::bind(id) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (listener, registration) = server;
    let path = match socket::path(id, false) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let exchange = thread::spawn(move || -> Result<_> {
        let connection = match listener.accept() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let pair = match connection.read() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok((listener, pair))
    });
    let session = match files::header::<Session>(&path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let (mut client, keys) = match socket::connect(&session, true) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match keys.request.send(
        &mut client,
        &Request::Wait { generation: 3 },
        frame::INBOUND,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let (listener, (request, waiting)) = match exchange.join() {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => return Err(error),
        Err(_) => return Err("listener failed".into()),
    };
    assert!(matches!(request, Request::Wait { generation: 3 }));
    assert!(waiting.waiting());
    drop(client);
    let end = Instant::now() + Duration::from_secs(2);
    while waiting.waiting() && Instant::now() < end {
        thread::sleep(Duration::from_millis(2));
    }
    assert!(!waiting.waiting());
    drop(waiting);
    let exchange = thread::spawn(move || -> Result<()> {
        let connection = match listener.accept() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let pair = match connection.read() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert!(matches!(pair.0, Request::Wait { generation: 3 }));
        assert!(pair.1.waiting());
        match pair.1.send(&Reply::Changed(4)) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    });
    let client = match Client::profile(id) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let result = match client.call(&Request::Wait { generation: 3 }) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(matches!(result, Reply::Changed(4)));
    match registration.close() {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    assert!(Client::profile(id).is_err());
    match exchange.join() {
        Ok(result) => result,
        Err(_) => Err("listener failed".into()),
    }
}
