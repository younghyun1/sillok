//! Stage only distributable files in the host archive. No credential paths are accepted.
use super::process::{copy, run};
use std::{env, fs, io, path::Path, process::Command};

/// Build in a private directory, then replace the previous archive in one rename.
pub(super) fn archive(folder: &Path, binaries: &Path) -> io::Result<()> {
    let platform = if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    };
    let name = format!(
        "sillok-relay-{}-{platform}-{}",
        env!("CARGO_PKG_VERSION"),
        env::consts::ARCH
    );
    let output = Path::new("target/host");
    match fs::create_dir_all(output) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let work = match tempfile::tempdir_in(output) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let root = work.path().join(&name);
    match copy(folder.join("sillok-relay"), root.join("bin/sillok-relay")) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for tool in ["sillok-setup", "sillok-backup"] {
        match copy(binaries.join(tool), root.join("bin").join(tool)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match fs::create_dir(root.join("web")) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match super::relay::tree(&folder.join("web"), &root.join("web")) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for file in [
        "postgresql/roles.sql",
        "postgresql/backup.sql",
        "sillok-backup.service",
        "sillok-backup.timer",
        "sillok-backup.cron",
        "sillok-relay.openrc",
        "postgresql/grants.sql",
        "postgresql/recovery.sql",
        "postgresql/recovery-end.sql",
        "sillok-relay.service",
        "sillok-relay-valkey.conf",
        "sillok-relay-push.conf",
        "sillok-relay-apns.conf",
        "sillok-relay-fcm.conf",
        "sillok-relay-webpush.conf",
        "valkey.conf.example",
        "relay.conf.example",
    ] {
        match copy(Path::new("deployment").join(file), root.join(file)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match copy(
        "docs/architecture/be/manual-deployment.md",
        root.join("README.md"),
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match copy(
        "docs/architecture/be/git-backup.md",
        root.join("git-backup.md"),
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let filename = format!("{name}.tar.gz");
    let staged = work.path().join(&filename);
    let dest = output.join(filename);
    match run(Command::new("tar")
        .arg("-czf")
        .arg(&staged)
        .arg("-C")
        .arg(work.path())
        .arg(&name))
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match fs::rename(staged, &dest) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    println!("Staged {}", dest.display());
    work.close()
}
