//! Read-only import of a user-pinned 1.x Git commit. No checkout, network, ref update or Git filters.

use crate::{
    domain::event::envelope::MAX_EVENT_BYTES,
    error::SillokError as Error,
    sync::layout::{self, Manifest},
};
use std::{
    io::{BufRead, BufReader, Read},
    path::{Component, Path},
    process::{Command, Stdio},
};
use uuid::Uuid;

pub struct Source<'a> {
    pub repository: &'a Path,
    pub revision: &'a str,
    pub directory: &'a str,
}

impl Source<'_> {
    /// Only full commit hashes and normal relative tree names are accepted. No revision expressions.
    pub(super) fn read(
        &self,
        archive: Uuid,
        mut consume: impl FnMut(String) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if !sillok_wire::mirror::valid_id(self.revision)
            || self.directory.is_empty()
            || self
                .directory
                .contains([':', '\\', '*', '?', '[', '\n', '\t'])
            || self.directory.starts_with('-')
            || Path::new(self.directory)
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(invalid());
        }
        let kind = match self.small(&["cat-file", "-t", self.revision]) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if kind != b"commit\n" {
            return Err(invalid());
        }
        let root = format!("{}:{}", self.revision, self.directory);
        let bytes = match self.small(&["cat-file", "blob", &format!("{root}/manifest.json")]) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let manifest: Manifest = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if manifest.format != layout::FORMAT
            || manifest.format_version != layout::FORMAT_VERSION
            || manifest.min_reader_version > layout::READER_VERSION
            || manifest.archive_id.as_bytes() != *archive.as_bytes()
        {
            return Err(Error::operation(
                "legacy_identity",
                "The previous archive identity or reader version does not match Work.",
            ));
        }
        let tree = format!("{root}/events");
        let listing = match self.small(&["ls-tree", "-z", &tree]) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut budget = layout::MAX_REMOTE_BYTES;
        for entry in listing.split(|b| *b == 0).filter(|bytes| !bytes.is_empty()) {
            let text = match std::str::from_utf8(entry) {
                Ok(value) => value,
                Err(_) => return Err(invalid()),
            };
            let Some((description, file)) = text.split_once('\t') else {
                return Err(invalid());
            };
            if !file.ends_with(".jsonl") {
                continue;
            }
            let Some(id) = description.strip_prefix("100644 blob ") else {
                return Err(invalid());
            };
            if !sillok_wire::mirror::valid_id(id) {
                return Err(invalid());
            }
            match self.lines(id, &mut budget, &mut consume) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// Pin local object lookup and disable lazy fetches, replacements and optional writes.
    fn run(
        &self,
        args: &[&str],
        read: impl FnOnce(&mut dyn Read) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut command = Command::new("git");
        for (key, _) in std::env::vars_os() {
            if key.to_str().is_some_and(|v| v.starts_with("GIT_")) {
                command.env_remove(key);
            }
        }
        command
            .current_dir(self.repository)
            .args(["--no-replace-objects", "--no-pager"])
            .args(args)
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = match command.spawn() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let result = match child.stdout.take() {
            Some(mut reader) => read(&mut reader),
            None => Err(invalid()),
        };
        if result.is_err()
            && let Err(error) = child.kill()
        {
            tracing::debug!(kind=?error.kind(),"Git reader already stopped");
        }
        let status = match child.wait() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match result {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if !status.success() {
            return Err(invalid());
        }
        Ok(())
    }

    fn small(&self, args: &[&str]) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        let result = self.run(args, |reader| {
            match reader.take(1_048_577).read_to_end(&mut out) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            if out.len() > 1_048_576 {
                return Err(invalid());
            }
            Ok(())
        });
        match result {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(out)
    }

    /// A single bounded event buffer is passed into encrypted staging.
    fn lines(
        &self,
        id: &str,
        budget: &mut u64,
        consume: &mut impl FnMut(String) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.run(&["cat-file", "blob", id], |reader| {
            let mut rows = BufReader::new(reader);
            loop {
                let mut line = String::new();
                let len = match rows
                    .by_ref()
                    .take(MAX_EVENT_BYTES as u64 + 3)
                    .read_line(&mut line)
                {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                if len == 0 {
                    return Ok(());
                }
                let Some(remaining) = budget.checked_sub(len as u64) else {
                    return Err(invalid());
                };
                *budget = remaining;
                if line.ends_with('\n') {
                    line.pop();
                }
                if line.ends_with('\r') {
                    line.pop();
                }
                if line.len() > MAX_EVENT_BYTES {
                    return Err(invalid());
                }
                if !line.trim().is_empty() {
                    match consume(line) {
                        Ok(_) => {}
                        Err(error) => return Err(error),
                    }
                }
            }
        })
    }
}

fn invalid() -> Error {
    Error::operation(
        "invalid_legacy_source",
        "Select a complete, trusted local Git commit and the directory containing its 1.x manifest.",
    )
}
