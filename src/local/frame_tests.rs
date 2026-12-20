//! Exercise the real socket framing with complete and fragmented I/O.
use super::{auth::Session, frame};
use crate::error::SillokError as Error;
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
};

/// Count calls to the socket itself, allowing an intentionally short read or write.
struct Counted {
    stream: UnixStream,
    writes: usize,
    chunk: usize,
}

impl Read for Counted {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let count = data.len().min(self.chunk);
        self.stream.read(&mut data[..count])
    }
}

impl Write for Counted {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.writes += 1;
        self.stream.write(&data[..data.len().min(self.chunk)])
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

/// An ordinary request needs three client writes and two server writes.
fn exchange(chunk: usize) -> Result<(usize, usize), Error> {
    let session = match Session::new() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (a, b) = match UnixStream::pair() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let count = |stream| Counted {
        stream,
        writes: 0,
        chunk,
    };
    std::thread::scope(|scope| {
        let auth = &session;
        let server = scope.spawn(move || -> Result<usize, Error> {
            let mut io = count(b);
            let keys = match auth.server(&mut io) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let request: String = match keys.request.read(&mut io, 7) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            assert_eq!(request, "seven");
            match keys.response.send(&mut io, &request, 7) {
                Ok(()) => Ok(io.writes),
                Err(error) => Err(error),
            }
        });
        let mut io = count(a);
        let keys = match session.client(&mut io) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match keys.request.send(&mut io, &"seven", 7) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        match keys.response.read::<String>(&mut io, 7) {
            Ok(reply) => assert_eq!(reply, "seven"),
            Err(error) => return Err(error),
        }
        match server.join() {
            Ok(Ok(writes)) => Ok((io.writes, writes)),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(io::Error::other("IPC test worker stopped").into()),
        }
    })
}

#[test]
fn complete_transcript() -> Result<(), Error> {
    match exchange(usize::MAX) {
        Ok(counts) => assert_eq!(counts, (3, 2)),
        Err(error) => return Err(error),
    }
    Ok(())
}

/// Force a one-byte system call for each byte of the original transcript.
#[test]
fn fragmented_transcript() -> Result<(), Error> {
    match exchange(1) {
        Ok(counts) => assert_eq!(counts, (111, 103)),
        Err(error) => return Err(error),
    }
    Ok(())
}

#[test]
fn prefix_stays_outside_the_limit_and_bootstrap_body() -> Result<(), Error> {
    let mut wire = Vec::new();
    assert!(frame::send(&mut wire, &"abc", 4).is_err());
    assert!(wire.is_empty());
    match frame::send(&mut wire, &"abc", 5) {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    assert_eq!(wire, b"\0\0\0\x05\"abc\"");
    assert!(frame::read::<String>(&mut wire.as_slice(), 4).is_err());
    assert!(frame::read::<String>(&mut &wire[..8], 5).is_err());
    Ok(())
}
