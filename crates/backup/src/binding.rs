//! Compare escrow with the actual dumped account binding, including on an otherwise unchanged run.
use crate::{
    envelope::tool,
    error::{Error, Result},
};
use data_encoding::{BASE64URL_NOPAD, HEXLOWER};
use sillok_wire::account::Lookup;
use std::process::Stdio;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdin},
};
use zeroize::Zeroizing;

/// Only this small table is printed. SQL is never executed by the backup process.
pub struct Check {
    child: Child,
    input: Option<ChildStdin>,
}

impl Check {
    pub fn start() -> Result<Self> {
        let mut child = match tool("pg_restore")
            .args([
                "--file=-",
                "--data-only",
                "--schema=public",
                "--table=account_binding",
            ])
            .stdin(Stdio::piped())
            .spawn()
        {
            Ok(value) => value,
            Err(_) => return Err(Error::Catalog),
        };
        let input = child.stdin.take();
        Ok(Self { child, input })
    }

    /// The reader may close early after it has passed the selected table.
    pub async fn feed(&mut self, data: &[u8]) -> Result<()> {
        if let Some(pipe) = self.input.as_mut() {
            match pipe.write_all(data).await {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => self.input = None,
                Err(_) => return Err(Error::Catalog),
            }
        }
        Ok(())
    }

    /// Require exactly one matching COPY row and a successful reader exit.
    pub async fn verify(mut self, key: &[u8]) -> Result<()> {
        drop(self.input.take());
        let Some(output) = self.child.stdout.take() else {
            return Err(Error::Catalog);
        };
        let mut raw = Zeroizing::new(Vec::with_capacity(16385));
        match output.take(16385).read_to_end(&mut raw).await {
            Ok(1..=16384) => {}
            _ => return Err(Error::Catalog),
        }
        match self.child.wait().await {
            Ok(status) if status.success() => {}
            _ => return Err(Error::Catalog),
        }
        let mut decoded = Zeroizing::new([0; 32]);
        if key.len() != 43 || BASE64URL_NOPAD.decode_mut(key, &mut *decoded).is_err() {
            return Err(Error::Config);
        }
        let expected = Lookup::new(&decoded).binding();
        let row = format!("t\t\\\\x{}", HEXLOWER.encode(&expected));
        let script = match std::str::from_utf8(&raw) {
            Ok(value) => value,
            Err(_) => return Err(Error::Binding),
        };
        let mut rows = script
            .lines()
            .skip_while(|line| !line.starts_with("COPY public.account_binding "));
        match (rows.next(), rows.next(), rows.next()) {
            (Some(_), Some(found), Some("\\.")) if found == row => Ok(()),
            _ => Err(Error::Binding),
        }
    }
}
