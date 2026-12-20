//! A single custom-format pg_dump provides one MVCC snapshot including forced-RLS tables.
use crate::{
    binding::Check,
    envelope::{self, MAX_PLAIN, tool},
    error::{Error, Result},
    options::Source,
};
use fastcdc::v2020::FastCDC;
use tokio::{
    io::AsyncReadExt,
    process::{Child, ChildStdout},
};
use zeroize::Zeroizing;

/// Sillok uses ordinary tables for all durable state. An empty table still has a TABLE DATA entry.
const REQUIRED: &[&str] = &[
    "__diesel_schema_migrations",
    "account",
    "device",
    "enrollment",
    "challenge",
    "login",
    "renewal",
    "stream",
    "member",
    "roster",
    "parcel",
    "bundle",
    "operation",
    "ack",
    "audit",
    "endpoint",
    "recovery",
    "maintenance",
    "retirement",
    "account_binding",
    "authenticator",
    "passkey",
    "backup_code",
];

/// pg_restore stops at the end of the catalog. A large database must not be buffered for this check.
async fn catalog(prefix: &[u8]) -> Result<()> {
    let mut cmd = tool("pg_restore");
    cmd.arg("--list");
    let output = match envelope::pipe(cmd, prefix, 512 * 1024, true).await {
        Ok(value) => value,
        Err(_) => return Err(Error::Catalog),
    };
    let text = match std::str::from_utf8(&output) {
        Ok(value) => value,
        Err(_) => return Err(Error::Catalog),
    };
    let tables: std::collections::HashSet<&str> = text
        .lines()
        .filter_map(|line| line.split_once(" TABLE DATA public "))
        .filter_map(|(_, tail)| tail.split_ascii_whitespace().next())
        .collect();
    if REQUIRED.iter().all(|table| tables.contains(*table)) {
        Ok(())
    } else {
        Err(Error::Catalog)
    }
}

/// In PostgreSQL 18 and 19, WriteHead writes 12 format bytes followed by seven signed four-byte integers.
/// Preserve all bytes for pg_restore. Never ignore a byte from a different or unknown header layout.
pub const PREFIX: usize = 47;
pub fn header(data: &[u8]) -> bool {
    data.len() >= PREFIX
        && data.starts_with(b"PGDMP\x01")
        && data[6] == 16
        && data[7] == 0
        && data[8] == 4
        && data[9] == 8
        && data[10] == 1
}

/// Keep one reusable input buffer. No temporary plaintext backup lives on the server.
pub struct Dump {
    child: Child,
    check: Check,
    stream: ChildStdout,
    bytes: Zeroizing<Vec<u8>>,
    start: usize,
    end: usize,
    eof: bool,
}

impl Dump {
    /// Force the backup role and database. Never import ambient libpq settings or enable row filtering.
    pub async fn open(source: &Source) -> Result<(Self, [u8; PREFIX])> {
        let mut cmd = tool("pg_dump");
        cmd.args([
            "--format=custom",
            "--compress=zstd:1",
            "--no-password",
            "--no-privileges",
            "--no-tablespaces",
            "--lock-wait-timeout=10s",
            "--username=sillok_backup",
            "--dbname=sillok",
            "--host",
        ])
        .arg(&source.postgres_socket)
        .arg("--port")
        .arg(source.postgres_port.to_string())
        .env("PGCONNECT_TIMEOUT", "8")
        .env("PGAPPNAME", "sillok-backup")
        .env(
            "PGPASSFILE",
            match source.pgpass.as_deref() {
                Some(path) => path,
                None => std::path::Path::new("/dev/null"),
            },
        );
        let mut child = match cmd.spawn() {
            Ok(value) => value,
            Err(_) => return Err(Error::Database),
        };
        let Some(stream) = child.stdout.take() else {
            return Err(Error::Database);
        };
        let check = match Check::start() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut dump = Self {
            check,
            child,
            stream,
            bytes: Zeroizing::new(vec![0; MAX_PLAIN * 2]),
            start: 0,
            end: 0,
            eof: false,
        };
        match dump.fill().await {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let data = &dump.bytes[..dump.end];
        if !header(data) {
            return Err(Error::Database);
        }
        match catalog(data).await {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let mut prefix = [0; PREFIX];
        prefix.copy_from_slice(&data[..PREFIX]);
        dump.start = PREFIX;
        Ok((dump, prefix))
    }

    /// Supply a full lookahead so pipe read boundaries do not influence block reuse.
    async fn fill(&mut self) -> Result<()> {
        if self.eof || self.end - self.start >= MAX_PLAIN {
            return Ok(());
        }
        self.bytes.copy_within(self.start..self.end, 0);
        self.end -= self.start;
        self.start = 0;
        while self.end < self.bytes.len() {
            match self.stream.read(&mut self.bytes[self.end..]).await {
                Ok(0) => {
                    self.eof = true;
                    break;
                }
                Ok(n) => match self.check.feed(&self.bytes[self.end..self.end + n]).await {
                    Ok(()) => self.end += n,
                    Err(error) => return Err(error),
                },
                Err(_) => return Err(Error::Database),
            }
        }
        Ok(())
    }

    /// Content-defined boundaries let an insert near the front reuse later sealed blocks.
    pub async fn next(&mut self) -> Result<Option<&[u8]>> {
        match self.fill().await {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let data = &self.bytes[self.start..self.end];
        if data.is_empty() {
            return Ok(None);
        }
        let mut cdc = FastCDC::new(data, 128 * 1024, 512 * 1024, MAX_PLAIN);
        let Some(chunk) = cdc.next() else {
            return Err(Error::Database);
        };
        if chunk.length == 0 || chunk.length > data.len() {
            return Err(Error::Database);
        }
        self.start += chunk.length;
        Ok(Some(&data[..chunk.length]))
    }

    /// A partial stream with an otherwise plausible catalog is still a failed dump.
    pub async fn finish(mut self, account: &[u8]) -> Result<()> {
        match self.child.wait().await {
            Ok(status) if self.eof && self.start == self.end && status.success() => {
                self.check.verify(account).await
            }
            _ => Err(Error::Database),
        }
    }
}
