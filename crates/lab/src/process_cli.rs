//! Measure full CLI invocations including startup, reads, durable writes and process teardown.
use crate::{
    Result,
    installation::PASSPHRASE,
    metrics::Distribution,
    process::{Programs, Running},
};
use serde_json::{Value, json};
use std::{io::Write, path::Path, process::Stdio, time::Instant};

const COMMANDS: &[&[&str]] = &[
    &["status", "--all"],
    &["day", "--date", "2026-12-19"],
    &["query", "--tag", "rare", "--limit", "32"],
    &["note", "Measured synthetic action"],
];

pub fn verify(programs: &Programs<'_>, binary: &Path) -> Result<()> {
    if !binary.is_absolute() || !binary.is_file() {
        return Err(anyhow::anyhow!("supply an absolute 1.2.0 executable path"));
    }
    let output = match programs
        .command(binary, &programs.previous)
        .arg("--version")
        .output()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !output.status.success() || String::from_utf8_lossy(&output.stdout).trim() != "sillok 1.2.0"
    {
        return Err(anyhow::anyhow!("comparison requires Sillok 1.2.0"));
    }
    Ok(())
}

fn once(
    programs: &Programs<'_>,
    exe: &Path,
    store: &Path,
    args: &[&str],
    password: bool,
) -> Result<u64> {
    let mut cmd = programs.command(exe, store);
    cmd.stdout(Stdio::null()).args(args);
    if password {
        cmd.args(["--password-stdin", "--standalone"])
            .stdin(Stdio::piped());
    }
    let start = Instant::now();
    let child = match cmd.spawn() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut running = Running(child);
    if password {
        let Some(mut pipe) = running.0.stdin.take() else {
            return Err(anyhow::anyhow!("missing CLI stdin"));
        };
        match writeln!(pipe, "{PASSPHRASE}") {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let exit = match running.0.wait() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let elapsed = start.elapsed();
    if !exit.success() {
        return Err(anyhow::anyhow!(
            "{} {args:?} exited with {exit}",
            exe.display()
        ));
    }
    Ok(elapsed.as_micros() as u64)
}

/// Alternate the first executable to limit bias from concurrent load and scheduling.
pub fn paired(programs: &Programs<'_>, previous: &Path, repeat: u16) -> Result<Vec<Value>> {
    let current = programs.sibling("sillok");
    let mut reports = Vec::new();
    for args in COMMANDS {
        let mut old = Vec::with_capacity(repeat.into());
        let mut new = Vec::with_capacity(repeat.into());
        for i in 0..=repeat {
            for legacy in [i % 2 == 0, i % 2 != 0] {
                let (exe, path, values) = if legacy {
                    (previous, &programs.previous, &mut old)
                } else {
                    (current.as_path(), &programs.profile, &mut new)
                };
                let time = match once(programs, exe, path, args, false) {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                if i != 0 {
                    values.push(time)
                }
            }
        }
        reports.push(json!({"arguments":args,"previous":Distribution::report(old),"current":Distribution::report(new)}));
    }
    Ok(reports)
}

/// Locked invocations do not benefit from an already open helper.
pub fn alone(programs: &Programs<'_>, repeat: u16) -> Result<Vec<Value>> {
    let current = programs.sibling("sillok");
    let mut reports = Vec::new();
    for args in COMMANDS {
        let mut samples = Vec::with_capacity(repeat.into());
        for _ in 0..repeat {
            let time = match once(programs, &current, &programs.profile, args, true) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            samples.push(time);
        }
        reports.push(json!({"arguments":args,"current":Distribution::report(samples)}));
    }
    Ok(reports)
}

/// Check diagnostics after measurement. Neither the credential nor an extra log line may enter stdout.
pub fn diagnostics(programs: &Programs<'_>) -> Result<()> {
    match formats(programs) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match hook(programs) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let output = match programs
        .command(&programs.sibling("sillok"), &programs.profile)
        .env("SILLOK_LOG", "trace")
        .args(["--json", "vault", "diagnostics"])
        .output()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !output.status.success() || String::from_utf8_lossy(&output.stdout).contains(PASSPHRASE) {
        return Err(anyhow::anyhow!(
            "helper diagnostics failed the output boundary check"
        ));
    }
    let envelope = match serde_json::from_slice::<Value>(&output.stdout) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let report = &envelope["data"]["payload"];
    if envelope["data"]["reply"] != "log"
        || report["capacity"] != 64
        || !report["recent"].is_array()
    {
        return Err(anyhow::anyhow!("unexpected helper diagnostic protocol"));
    }
    let clear = match programs
        .command(&programs.sibling("sillok"), &programs.profile)
        .args(["--json", "vault", "diagnostics", "--clear"])
        .output()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let cleared = match serde_json::from_slice::<Value>(&clear.stdout) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !clear.status.success() || cleared["data"]["valid"] != true {
        return Err(anyhow::anyhow!("helper diagnostics did not clear"));
    }
    Ok(())
}

/// A hook must reach the same unlocked owner as the interactive status command.
fn hook(programs: &Programs<'_>) -> Result<()> {
    let mut child = match programs
        .command(&programs.sibling("sillok"), &programs.profile)
        .env_remove("CLAUDE_ENV_FILE")
        .arg("hook")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut input = match child.stdin.take() {
        Some(pipe) => pipe,
        None => return Err(anyhow::anyhow!("missing hook stdin")),
    };
    let event = json!({"hook_event_name":"SessionStart","session_id":"sillok-lab","source":"startup","cwd":programs.home});
    match serde_json::to_writer(&mut input, &event) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    drop(input);
    let output = match child.wait_with_output() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let reply = match serde_json::from_slice::<Value>(&output.stdout) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if !output.status.success() || reply["hookSpecificOutput"]["hookEventName"] != "SessionStart" {
        return Err(anyhow::anyhow!(
            "missing session status for unlocked profile"
        ));
    }
    Ok(())
}

/// Check caller-selected formats across an already running helper, independently of its environment.
fn formats(programs: &Programs<'_>) -> Result<()> {
    let read = |preference: &str, flags: &[&str]| -> Result<Vec<u8>> {
        let output = match programs
            .command(&programs.sibling("sillok"), &programs.profile)
            .env("SILLOK_OUTPUT", preference)
            .args(flags)
            .args(["day", "--date", "2026-12-19"])
            .output()
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !output.status.success() || !output.stderr.is_empty() {
            return Err(anyhow::anyhow!(
                "unexpected output for {preference} {flags:?}"
            ));
        }
        Ok(output.stdout)
    };
    let compact = match read("compact", &[]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let json = match read("human", &["--json"]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let human = match read("json", &["--human"]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let env_human = match read("human", &[]) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let data = match serde_json::from_slice::<Value>(&compact) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let envelope = match serde_json::from_slice::<Value>(&json) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if envelope["ok"] != true
        || envelope["command"] != "day"
        || envelope["data"] != data
        || envelope["warnings"] != json!([])
        || data["date"] != "2026-12-19"
        || !data["records"].is_array()
        || human != env_human
        || !human.starts_with(b"2026-12-19 (UTC)\n")
    {
        return Err(anyhow::anyhow!(
            "helper output disagrees with the requested format"
        ));
    }
    Ok(())
}
