//! Exercise the installed command boundary against a disposable encrypted profile.
use sillok::{
    error::SillokError as Error,
    storage::path::with_suffix,
    vault::{migration, profile::Vault},
};
use sillok_wire::{box_key::Cost, local::Kit};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use uuid::Uuid;

const PASSWORD: &str = "local inbox test fixture password";

fn invoke(path: &Path, args: &[&str], input: &str) -> Result<serde_json::Value, Error> {
    let mut child = match Command::new(env!("CARGO_BIN_EXE_sillok"))
        .arg("--store")
        .arg(path)
        .arg("--json")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if let Some(mut stdin) = child.stdin.take()
        && let Err(error) = stdin.write_all(input.as_bytes())
    {
        return Err(error.into());
    }
    let output = match child.wait_with_output() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let bytes = if output.status.success() {
        output.stdout
    } else {
        output.stderr
    };
    match serde_json::from_slice(&bytes) {
        Ok(value) => Ok(value),
        Err(error) => Err(error.into()),
    }
}

#[test]
fn linked_creates_are_private_and_replayed_once() -> Result<(), Error> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = dir.path().join("store");
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let profile = match migration::enroll(&path, PASSWORD, &kit, false, Cost::PORTABLE) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let spool = with_suffix(&path, &format!(".inbox-{profile}"));
    let objective = match invoke(&path, &["objective", "add", "Private fixture"], "") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(objective["data"]["queued"], true, "{objective}");
    let parent = match objective["data"]["id"].as_str() {
        Some(value) => value,
        None => return Err(Error::Usage("Missing parent".into())),
    };
    for args in [
        vec!["status"],
        vec!["objective", "complete", parent],
        vec!["show", parent],
    ] {
        let result = match invoke(&path, &args, "") {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(result["error"]["code"], "vault_locked", "{result}");
    }
    let args = ["note", "--stdin", "--parent", parent];
    let invalid = match invoke(&path, &args, "{\"text\":\"first\"}\n{}") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(invalid["error"]["code"], "invalid_batch_line");
    assert!(!spool.join("2.age").exists());
    let batch = match invoke(
        &path,
        &args,
        "{\"text\":\"first\",\"body\":\"body\"}\n{\"text\":\"second\"}",
    ) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(batch["data"]["queued"], true, "{batch}");
    let first = spool.join("1.age");
    let packet = match fs::read(&first) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    assert!(!packet.windows(7).any(|bytes| bytes == b"Private"));
    if let Err(error) = fs::write(spool.join("0.age"), b"corrupt") {
        return Err(error.into());
    }
    assert!(Vault::unlock(&path, "wrong password").is_err());
    assert!(first.exists());
    let mut vault = match Vault::unlock(&path, PASSWORD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(spool.join("0.age").exists());
    assert!(!first.exists() && !spool.join("2.age").exists());
    let item = match serde_json::from_value::<Uuid>(batch["data"]["ids"][0].clone()) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let key = sillok_core::client::Ref {
        archive: vault.work(),
        item,
    };
    let detail = match vault.detail(key) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(detail.item.note.as_deref(), Some("body"));
    assert_eq!(
        detail.item.parent.map(|id| id.to_string()).as_deref(),
        Some(parent)
    );
    let before = match vault.generation() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if let Err(error) = fs::remove_file(spool.join("0.age")) {
        return Err(error.into());
    }
    if let Err(error) = fs::write(&first, packet) {
        return Err(error.into());
    }
    if let Err(error) = vault.drain_inbox() {
        return Err(error);
    }
    assert!(!first.exists());
    assert!(matches!(vault.generation(),Ok(value) if value==before));
    vault.doctor()
}

#[test]
fn concurrent_writers_survive_restart() -> Result<(), Error> {
    let dir = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let path = dir.path().join("store");
    let kit = match Kit::generate() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if let Err(error) = migration::enroll(&path, PASSWORD, &kit, false, Cost::PORTABLE) {
        return Err(error);
    }
    let writers: Vec<_> = (0..8)
        .map(|index| {
            let path = path.clone();
            std::thread::spawn(move || {
                invoke(
                    &path,
                    &[
                        "note",
                        &format!("writer {index}"),
                        "--at",
                        "2026-01-01T00:00:00Z",
                    ],
                    "",
                )
            })
        })
        .collect();
    let mut ids = Vec::new();
    for writer in writers {
        let result = match writer.join() {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => return Err(error),
            Err(_) => return Err(Error::Usage("Writer stopped".into())),
        };
        assert_eq!(result["data"]["queued"], true, "{result}");
        match serde_json::from_value::<Uuid>(result["data"]["id"].clone()) {
            Ok(id) => ids.push(id),
            Err(error) => return Err(error.into()),
        }
    }
    let vault = match Vault::unlock(&path, PASSWORD) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for (index, item) in ids.into_iter().enumerate() {
        let key = sillok_core::client::Ref {
            archive: vault.work(),
            item,
        };
        let detail = match vault.detail(key) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(detail.item.title, format!("writer {index}"));
        assert_eq!(detail.created, 1_767_225_600_000);
    }
    vault.doctor()
}
