//! Windows synchronous named pipes reject socket timeouts. Use IOCP with a single shared driver.
//! The short-lived calling thread parks on each operation. No timer runs on an idle generation watch.

use interprocess::local_socket::{
    ListenerOptions, Name,
    tokio::{self as pipes, prelude::*},
};
use std::{
    io::{self, Read, Write},
    pin::Pin,
    sync::OnceLock,
    task::{Context, Waker},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt, ReadBuf},
    runtime::{Builder, Runtime},
};

const LIMIT: Duration = Duration::from_secs(5);

/// Never call Runtime::block_on inside an existing desktop or background executor.
fn driver() -> io::Result<&'static Runtime> {
    static IO: OnceLock<io::Result<Runtime>> = OnceLock::new();
    match IO.get_or_init(|| {
        Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("sillok-iocp")
            .enable_all()
            .build()
    }) {
        Ok(value) => Ok(value),
        Err(error) => Err(io::Error::new(
            error.kind(),
            "Cannot initialize named pipe I/O",
        )),
    }
}

/// Timers and overlapped operations share the same driver, even when the caller has a different runtime.
fn wait<T>(limit: Option<Duration>, task: impl Future<Output = io::Result<T>>) -> io::Result<T> {
    let runtime = match driver() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let _guard = runtime.enter();
    match limit {
        Some(duration) => match futures_executor::block_on(tokio::time::timeout(duration, task)) {
            Ok(result) => result,
            Err(_) => Err(io::ErrorKind::TimedOut.into()),
        },
        None => futures_executor::block_on(task),
    }
}

/// The descriptor supplied by the caller is used before creating the first pipe instance.
pub struct Listener(pipes::Listener);
impl Listener {
    pub fn bind(options: ListenerOptions<'_>) -> io::Result<Self> {
        let runtime = match driver() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let _guard = runtime.enter();
        let listener = match options.create_tokio() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self(listener))
    }

    /// A listener blocks until an authenticated-client handshake can be started.
    pub fn accept(&self) -> io::Result<Stream> {
        let stream = match wait(None, self.0.accept()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Stream::new(stream))
    }
}

pub struct Stream {
    inner: pipes::Stream,
    read_limit: Option<Duration>,
}

impl Stream {
    fn new(inner: pipes::Stream) -> Self {
        Self {
            inner,
            read_limit: Some(LIMIT),
        }
    }

    pub fn connect(name: Name<'_>) -> io::Result<Self> {
        let stream = match wait(Some(LIMIT), pipes::Stream::connect(name)) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self::new(stream))
    }

    /// Only the long-poll response may wait without a timeout. All writes stay bounded.
    pub fn replies(&mut self, watch: bool) {
        self.read_limit = if watch {
            None
        } else {
            Some(Duration::from_secs(15))
        };
    }

    /// A waiter has already sent its single request. Extra data, EOF or an error retires it.
    pub fn waiting(&self) -> bool {
        let Ok(runtime) = driver() else {
            return false;
        };
        let _guard = runtime.enter();
        let mut byte = [0u8; 1];
        let mut buf = ReadBuf::new(&mut byte);
        let mut stream = &self.inner;
        Pin::new(&mut stream)
            .poll_read(&mut Context::from_waker(Waker::noop()), &mut buf)
            .is_pending()
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        wait(self.read_limit, self.inner.read(buf))
    }
}
impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        wait(Some(LIMIT), self.inner.write(buf))
    }
    fn flush(&mut self) -> io::Result<()> {
        wait(Some(LIMIT), self.inner.flush())
    }
}
