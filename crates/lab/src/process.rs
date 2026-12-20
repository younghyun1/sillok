//! Compare installed programs on matched, disposable profiles. Never re-use a caller's archive.
use crate::{
    Result, fixtures, installation::PASSPHRASE, legacy, process_cli, process_ui, resources::Sample,
};
use jiff::Timestamp;
use serde_json::{Value, json};
use sillok::{
    local::{
        api::{Reply, Request},
        channel, frame,
        startup::Start,
    },
    vault::{migration, profile::Vault},
};
use sillok_wire::{box_key::Cost, local::Kit};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Instant,
};

#[derive(clap::Args)]
pub struct Trial {
    /// Absolute path to a 1.2.0 executable built with matching settings. Omit for GUI-only trials.
    #[arg(long, required_unless_present = "desktop")]
    previous: Option<PathBuf>,
    #[arg(long,default_value_t=100,value_parser=clap::value_parser!(u16).range(1..=1000))]
    samples: u16,
    /// Separate runs, each with its own password derivation. Zero disables.
    #[arg(long,default_value_t=1,value_parser=clap::value_parser!(u16).range(0..=100))]
    standalone: u16,
    /// Use the desktop binary compiled with the probe feature.
    #[arg(long)]
    desktop: bool,
    #[arg(long,default_value_t=100,value_parser=clap::value_parser!(u16).range(1..=1000))]
    launches: u16,
    #[arg(long,default_value_t=1000,value_parser=clap::value_parser!(u16).range(0..=10000))]
    turns: u16,
    #[arg(long,default_value_t=300,value_parser=clap::value_parser!(u32).range(0..=86400))]
    idle: u32,
    #[arg(long,default_value_t=12500,value_parser=clap::value_parser!(u32).range(12500..=1000000))]
    events: u32,
    #[arg(long)]
    parent: Option<PathBuf>,
}

/// Guard helper and window lifetimes including errors on their inherited pipes.
pub(super) struct Running(pub Child);
impl Drop for Running {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(Some(_))) {
            return;
        }
        if let Err(error) = self.0.kill() {
            tracing::warn!(error=%error,"Cannot stop isolated client");
        }
        if let Err(error) = self.0.wait() {
            tracing::warn!(error=%error,"Cannot reap isolated client");
        }
    }
}

/// The synthetic home, working directory and profiles are removed as one unit.
pub(super) struct Programs<'a> {
    pub home: &'a Path,
    pub exe: PathBuf,
    pub profile: PathBuf,
    pub previous: PathBuf,
}

impl Programs<'_> {
    /// All current programs are siblings of the lab, including on Windows.
    pub fn sibling(&self, name: &str) -> PathBuf {
        self.exe
            .with_file_name(format!("{name}{}", env::consts::EXE_SUFFIX))
    }

    pub fn command(&self, exe: &Path, profile: &Path) -> Command {
        let mut cmd = Command::new(exe);
        cmd.current_dir(self.home)
            .env("HOME", self.home)
            .env("XDG_CONFIG_HOME", self.home.join("config"))
            .env("XDG_CACHE_HOME", self.home.join("cache"))
            .env("XDG_DATA_HOME", self.home.join("data"))
            .env("GIT_CEILING_DIRECTORIES", self.home)
            .env("SILLOK_STORE", profile)
            .env("TZ", "UTC")
            .env("SILLOK_TZ", "UTC")
            .env("SILLOK_AUTOSYNC", "0")
            .env("SILLOK_SKILL_AUTOUPDATE", "0")
            .stdin(Stdio::null());
        for key in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "CODEX_HOME",
            "CLAUDE_CONFIG_DIR",
            "SILLOK_OUTPUT",
            "SILLOK_LOG",
            "SILLOK_ACTOR",
            "SILLOK_SESSION",
            "SILLOK_LEGACY_STORE",
            "SILLOK_PROBE_TURNS",
            "SILLOK_PROBE_IDLE",
        ] {
            cmd.env_remove(key);
        }
        cmd
    }

    /// Measure helper startup separately. No private input is passed on a command line.
    fn helper(&self) -> Result<(Running, u128)> {
        let cmd = self.command(&self.sibling("sillok-helper"), &self.profile);
        self.launch(cmd)
    }

    /// Accept extra environment isolation from the two-helper notification fixture.
    pub(super) fn launch(&self, mut cmd: Command) -> Result<(Running, u128)> {
        cmd.arg("--store")
            .arg(&self.profile)
            .arg("--inherited")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let started = Instant::now();
        let child = match cmd.spawn() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut helper = Running(child);
        let (Some(mut input), Some(mut output)) = (helper.0.stdin.take(), helper.0.stdout.take())
        else {
            return Err(anyhow::anyhow!("missing helper pipes"));
        };
        let start = Start {
            password: PASSPHRASE.into(),
            use_keychain: false,
            remember: false,
        };
        match frame::send(&mut input, &start, 8192) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        drop(input);
        let status: Reply = match frame::read(&mut output, 65536) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let status = match status.checked() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !matches!(status, Reply::Ok) {
            return Err(anyhow::anyhow!("unexpected helper startup"));
        }
        Ok((helper, started.elapsed().as_micros()))
    }

    fn stop(&self, mut helper: Running) -> Result<()> {
        match process_cli::diagnostics(self) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let status = match channel::call(&self.profile, &Request::Lock) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !matches!(status, Reply::Locked) {
            return Err(anyhow::anyhow!("helper did not lock"));
        }
        let exit = match helper.0.wait() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !exit.success() {
            return Err(anyhow::anyhow!("helper shutdown failed"));
        }
        Ok(())
    }
}

/// Interleave the two CLI versions on identical data. Seed schedules only for the UI trial.
pub fn run(options: Trial) -> Result<()> {
    let parent = match options.parent {
        Some(path) => path,
        None => env::temp_dir(),
    };
    let parent = match parent.canonicalize() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let dir = match tempfile::Builder::new()
        .prefix("sillok-process-")
        .tempdir_in(&parent)
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let exe = match env::current_exe() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let programs = Programs {
        home: dir.path(),
        exe,
        profile: dir.path().join("current.db"),
        previous: dir.path().join("previous.db"),
    };
    if let Some(binary) = &options.previous {
        match process_cli::verify(&programs, binary) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let now = match "2026-12-20T18:00:00Z".parse::<Timestamp>() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match legacy::populate(&programs.profile, options.events, now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    if options.previous.is_some() {
        match fs::copy(&programs.profile, &programs.previous) {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    match migration::enroll(&programs.profile, PASSPHRASE, &kit, true, Cost::PORTABLE) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    drop(kit);
    let cli = match &options.previous {
        Some(binary) => {
            let (helper, start_us) = match programs.helper() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let paired = match process_cli::paired(&programs, binary, options.samples) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let sample = Sample::child(helper.0.id());
            match programs.stop(helper) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            let standalone = match process_cli::alone(&programs, options.standalone) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            json!({"helper_password_start_us":start_us,"helper":sample,"paired":paired,"standalone":standalone})
        }
        None => Value::Null,
    };
    let screen = if options.desktop {
        let mut vault = match Vault::unlock(&programs.profile, PASSPHRASE) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match fixtures::schedules(&mut vault, false) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        drop(vault);
        let (helper, start_us) = match programs.helper() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let report = match process_ui::collect(
            &programs,
            helper.0.id(),
            options.launches,
            options.turns,
            options.idle,
        ) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match programs.stop(helper) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        json!({"helper_password_start_us":start_us,"windows":report})
    } else {
        Value::Null
    };
    let report = json!({"events":options.events,"units":"microseconds","kdf":"portable","cli":cli,"desktop":screen});
    let mut out = std::io::stdout().lock();
    match serde_json::to_writer(&mut out, &report) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    match out.write_all(b"\n") {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
