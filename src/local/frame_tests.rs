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
    wire.extend_from_within(..);
    let mut pipe = wire.as_slice();
    for _ in 0..2 {
        let value = match frame::read::<String>(&mut pipe, 5) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(value, "abc");
    }
    assert!(pipe.is_empty());
    Ok(())
}

/// A deterministic stream can simulate interruption and count successful
/// reads without depending on the kernel's choice of socket fragmentation.
struct Interrupted<'a> {
    remaining: &'a [u8],
    calls: usize,
}

impl Read for Interrupted<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.calls += 1;
        if self.calls == 1 {
            return Err(io::ErrorKind::Interrupted.into());
        }
        self.remaining.read(buf)
    }
}

#[test]
fn small_and_large_sealed_frames_preserve_limits() -> Result<(), Error> {
    use super::protection::Exchange;
    let instance = uuid::Uuid::new_v4();
    // Two JSON quotes, the length, tag and nonce account for 34 bytes.
    for length in [1, frame::SMALL - 34, frame::SMALL - 33, 16_384] {
        let derive = || Exchange::derive(&[1; 32], instance, &[2; 32], &[3; 32]);
        let tx = match derive() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let message = "x".repeat(length);
        let mut wire = Vec::new();
        match tx.request.send(&mut wire, &message, length + 2) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let read = |reader: &mut Interrupted<'_>, limit| match derive() {
            Ok(rx) => rx.request.read::<String>(reader, limit),
            Err(error) => Err(error),
        };
        let mut data = Interrupted {
            remaining: &wire,
            calls: 0,
        };
        let reply = match read(&mut data, length + 2) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(reply, message);
        assert_eq!(data.calls, 2 + usize::from(wire.len() > frame::SMALL));
        assert!(data.remaining.is_empty());
        for end in [0, 1, 3, 4, wire.len() - 1] {
            let mut short = Interrupted {
                remaining: &wire[..end],
                calls: 0,
            };
            assert!(read(&mut short, length + 2).is_err());
        }
        let mut excess = Interrupted {
            remaining: &wire,
            calls: 0,
        };
        assert!(read(&mut excess, length + 1).is_err());
    }
    Ok(())
}
