//! A per-user trust root and monotonic high-water mark, independent of the shared data directory.

use directories::BaseDirs;
use jiff::Timestamp;
use semver::Version;
use serde::{Deserialize, Serialize};
use sillok::{error::SillokError as Error, vault::files};
use sillok_wire::{publisher::Trust, update::SignedRelease};
use std::{
    env,
    fs::{self, File},
    path::{Path, PathBuf},
};

pub struct Store {
    directory: PathBuf,
    target: String,
    _lock: File,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    trust: Trust,
    pin: String,
    sequence: u64,
    version: Version,
    current: Option<(SignedRelease, SignedRelease)>,
}

/// The installed version is an additional floor even before the first accepted update.
fn installed() -> Result<Version, Error> {
    match Version::parse(env!("CARGO_PKG_VERSION")) {
        Ok(version) => Ok(version),
        Err(_) => Err(Error::Usage("Malformed installed version.".into())),
    }
}

fn refuse() -> Error {
    Error::operation(
        "update_policy",
        "Check the trusted key pin, package target, expiry and version floor.",
    )
}

impl Store {
    pub fn local() -> Result<Self, Error> {
        let dirs = match BaseDirs::new() {
            Some(value) => value,
            None => return Err(refuse()),
        };
        Self::open(dirs.data_local_dir().join("sillok/updates"))
    }

    /// Serialize both pin replacement and staging, even across independent installer processes.
    pub fn open(directory: PathBuf) -> Result<Self, Error> {
        match fs::create_dir_all(&directory) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let meta = match fs::symlink_metadata(&directory) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !meta.is_dir() {
            return Err(refuse());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                match fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)) {
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
        let lock = match File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .read(true)
            .open(directory.join("state.lock"))
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if lock.try_lock().is_err() {
            return Err(Error::Busy("Another update is running.".into()));
        }
        let target = format!("desktop-{}-{}", env::consts::OS, env::consts::ARCH);
        Ok(Self {
            directory,
            target,
            _lock: lock,
        })
    }

    /// No signing file or root is read from the candidate package.
    fn read(&self) -> Result<State, Error> {
        let state = match files::header::<State>(&self.directory.join("trusted")) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let pin = match state.trust.pin() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if pin != state.pin {
            return Err(refuse());
        }
        Ok(state)
    }

    /// Local reprovisioning is explicit. Changing publishers cannot reset the counter or version.
    pub fn trust(
        &self,
        trust: Trust,
        pin: &str,
        minimum: u64,
        replace: Option<&str>,
    ) -> Result<(), Error> {
        let expected = match trust.pin() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if pin != expected {
            return Err(refuse());
        }
        let mut version = match installed() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut old = None;
        if let Some(prior) = replace {
            let state = match self.read() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if state.pin != prior || state.sequence > minimum {
                return Err(refuse());
            }
            version = version.max(state.version);
            old = state.current;
        }
        let state = State {
            trust,
            pin: expected,
            sequence: minimum,
            version,
            current: None,
        };
        match files::write(&self.directory.join("trusted"), &state, replace.is_some()) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        self.forget(old);
        Ok(())
    }

    /// The payload name never comes from a feed, archive member or user-provided string.
    fn package(&self, signed: &SignedRelease) -> PathBuf {
        let suffix = match env::consts::OS {
            "windows" => "msix",
            "macos" => "zip",
            _ => "tar.gz",
        };
        self.directory
            .join(format!("Sillok-{}.{suffix}", signed.release.sequence))
    }

    /// Discard only superseded local copies after a successful pointer change.
    fn forget(&self, previous: Option<(SignedRelease, SignedRelease)>) {
        if let Some((old, _)) = previous
            && fs::remove_file(self.package(&old)).is_err()
        {
            eprintln!("Could not remove the previous staged package.");
        }
    }

    /// Verify the exact private copy. A crash before the final state write permits retrying the same signed artifact.
    pub fn stage(
        &self,
        release: SignedRelease,
        review: SignedRelease,
        artifact: &Path,
        now: Timestamp,
    ) -> Result<PathBuf, Error> {
        let mut state = match self.read() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let current = match installed() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !release
            .release
            .version
            .cmp_precedence(&current.max(state.version))
            .is_gt()
        {
            return Err(refuse());
        }
        match release.authorize(&review, &state.trust, state.sequence, &self.target, now) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let mut temp = match super::payload::copy(artifact, &self.directory, release.release.size) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let sequence = match release.verify(
            &review,
            &state.trust,
            state.sequence,
            &self.target,
            now,
            temp.as_file_mut(),
        ) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let target = self.package(&release);
        match files::publish(temp, &target, true) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        state.sequence = sequence;
        state.version = release.release.version.clone();
        let previous = state.current.replace((release, review));
        match files::write(&self.directory.join("trusted"), &state, true) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        self.forget(previous);
        Ok(target)
    }

    /// Re-check both proofs, the clock and the current filesystem object immediately before handoff.
    pub fn ready(&self, now: Timestamp) -> Result<PathBuf, Error> {
        let state = match self.read() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Some((release, review)) = &state.current else {
            return Err(refuse());
        };
        let current = match installed() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if release.release.sequence != state.sequence
            || release.release.version != state.version
            || !state.version.cmp_precedence(&current).is_gt()
        {
            return Err(refuse());
        }
        let path = self.package(release);
        let meta = match fs::symlink_metadata(&path) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !meta.is_file() {
            return Err(refuse());
        }
        let input = match File::open(&path) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match release.verify(
            review,
            &state.trust,
            state.sequence.saturating_sub(1),
            &self.target,
            now,
            input,
        ) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(path)
    }

    /// Never present a cached filename as proof of availability.
    pub fn status(&self) -> Result<(), Error> {
        println!("Target {}", self.target);
        let state = match self.read() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        println!(
            "Publisher pin {}\nVersion {}\nSequence {}",
            state.pin, state.version, state.sequence
        );
        Ok(())
    }
}
