//! Per-user Unix sockets and non-remote Windows named pipes with an owner-only DACL.

use super::auth::{Session, denied};
#[cfg(windows)]
use super::pipe::{Listener, Stream};
use crate::error::SillokError as Error;
#[cfg(unix)]
use interprocess::local_socket::{Listener, Stream};
use interprocess::local_socket::{ListenerOptions, Name, prelude::*};
use std::path::PathBuf;
#[cfg(unix)]
use std::time::Duration;
use uuid::Uuid;

/// A private rendezvous directory outside the user's synced store.
#[cfg(unix)]
fn directory(create: bool) -> Result<PathBuf, Error> {
    use std::{
        fs,
        os::unix::fs::{DirBuilderExt, MetadataExt},
    };
    let uid = rustix::process::geteuid().as_raw();
    // A short absolute path stays below Darwin's socket path limit.
    let path = PathBuf::from(format!("/tmp/sillok-{uid}"));
    if create {
        match fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    let meta = match fs::symlink_metadata(&path) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(denied());
    }
    Ok(path)
}

/// Windows retains this file under the user's non-roaming application data.
#[cfg(windows)]
fn directory(create: bool) -> Result<PathBuf, Error> {
    let dirs = match directories::ProjectDirs::from("dev", "Sillok", "Sillok") {
        Some(v) => v,
        None => return Err(denied()),
    };
    let path = dirs.data_local_dir().join("sessions");
    if create {
        match std::fs::create_dir_all(&path) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(path)
}

/// Read-only lookups never create a directory.
pub fn path(profile: Uuid, create: bool) -> Result<PathBuf, Error> {
    let root = match directory(create) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(root.join(format!("{profile}.session")))
}

/// Only generated identifiers may form endpoints.
#[cfg(unix)]
fn name(session: &Session) -> Result<Name<'static>, Error> {
    use interprocess::local_socket::GenericFilePath;
    let root = match directory(false) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let name = match root
        .join(session.instance.simple().to_string())
        .to_fs_name::<GenericFilePath>()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(name)
}

#[cfg(windows)]
fn name(session: &Session) -> Result<Name<'static>, Error> {
    use interprocess::local_socket::GenericNamespaced;
    let name =
        match format!("sillok-{}", session.instance.simple()).to_ns_name::<GenericNamespaced>() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
    Ok(name)
}

/// Forbid all non-owner access before accepting the first byte.
pub fn bind(session: &Session) -> Result<Listener, Error> {
    let endpoint = match name(session) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let options = ListenerOptions::new().name(endpoint);
    #[cfg(unix)]
    let options = {
        use interprocess::os::unix::local_socket::ListenerOptionsExt;
        options.mode(0o600)
    };
    #[cfg(windows)]
    let options = {
        use interprocess::os::windows::{
            local_socket::ListenerOptionsExt, security_descriptor::SecurityDescriptor,
        };
        let descriptor = match SecurityDescriptor::deserialize(widestring::u16cstr!(
            "D:P(D;;GA;;;NU)(A;;GA;;;OW)"
        )) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        options.security_descriptor(descriptor)
    };
    #[cfg(windows)]
    let created = Listener::bind(options);
    #[cfg(unix)]
    let created = options.create_sync();
    let listener = match created {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(listener)
}

/// Check the authenticated OS principal on both ends. Never authorize by PID.
#[cfg(unix)]
pub fn check(socket: &Stream) -> Result<(), Error> {
    #[cfg(unix)]
    {
        let peer = match socket.peer_creds() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if peer.euid() != Some(rustix::process::geteuid().as_raw()) {
            return Err(denied());
        }
    }
    match socket.set_recv_timeout(Some(Duration::from_secs(5))) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match socket.set_send_timeout(Some(Duration::from_secs(5))) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Bound the authentication window separately from waiting for a change.
pub fn connect(
    session: &Session,
    watch: bool,
) -> Result<(Stream, super::protection::Exchange), Error> {
    let endpoint = match name(session) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut socket = match Stream::connect(endpoint) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    #[cfg(unix)]
    match check(&socket) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let exchange = match session.client(&mut socket) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    #[cfg(windows)]
    socket.replies(watch);
    #[cfg(unix)]
    match socket.set_recv_timeout(if watch {
        None
    } else {
        Some(Duration::from_secs(15))
    }) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok((socket, exchange))
}
