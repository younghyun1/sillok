//! A real pacman database in a disposable root. No system package, user data or session bus is used.

use super::{pacman, process::run};
use std::{
    fs,
    io::{self, Seek, Write},
    num::NonZeroU32,
    path::Path,
    process::Command,
};

/// Provide every mutable path, disable scriptlets and leave dependency checks to makepkg.
/// The isolated root deliberately contains no OS packages or configured repositories.
fn manager(root: &Path) -> Command {
    let mut manager = Command::new("fakeroot");
    manager
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", root.join("home"))
        .current_dir(root)
        .arg("pacman")
        .arg("--root")
        .arg(root)
        .arg("--dbpath")
        .arg(root.join("database"))
        .arg("--cachedir")
        .arg(root.join("cache"))
        .arg("--gpgdir")
        .arg(root.join("keyring"))
        .arg("--config")
        .arg(root.join("pacman.conf"))
        .arg("--logfile")
        .arg(root.join("log"))
        .arg("--hookdir")
        .arg(root.join("hooks"))
        .arg("--noconfirm");
    manager
}

/// Run the installed CLI with temporary home, credentials, vault and working directory.
fn cli(root: &Path, args: &[&str]) -> io::Result<Vec<u8>> {
    let mut input = match tempfile::tempfile_in(root) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match input.write_all(b"Temporary installer regression fixture\n") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match input.rewind() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let home = root.join("home");
    let output = match Command::new(root.join("usr/bin/sillok"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &home)
        .env("SILLOK_SKILL_AUTOUPDATE", "0")
        .env("SILLOK_STORE", home.join("tasks.db"))
        .current_dir(&home)
        .stdin(input)
        .args(["--standalone", "--password-stdin"])
        .args(args)
        .output()
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "packaged CLI returned {}",
            output.status
        )));
    }
    Ok(output.stdout)
}

/// Check install, replacement and removal using the same layout as an unsigned local build.
#[test]
#[ignore = "Requires a staged Linux desktop, Arch makepkg, fakeroot, pacman and desktop-file-utils"]
fn arch_upgrade_preserves_an_encrypted_profile() -> io::Result<()> {
    let temp = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let root = match temp.path().canonicalize() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for directory in ["home", "database", "cache", "keyring", "hooks"] {
        match fs::create_dir(root.join(directory)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match fs::write(
        root.join("pacman.conf"),
        "[options]\nArchitecture = auto\nLocalFileSigLevel = Never\n",
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let home = root.join("home");
    let layout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/desktop/linux");
    let layout = match layout.canonicalize() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let version = match pacman::version(env!("CARGO_PKG_VERSION")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let arch = std::env::consts::ARCH;
    let entry = root.join("usr/share/applications/dev.cyh.Sillok.desktop");
    let icon = root.join("usr/share/icons/hicolor/scalable/apps/dev.cyh.Sillok.svg");
    for number in [1, 2] {
        let Some(revision) = NonZeroU32::new(number) else {
            return Err(io::Error::other("Missing package revision"));
        };
        match pacman::package(&layout, &root, revision) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let pkg = root.join(format!(
            "sillok-preview-{version}-{revision}-{arch}.pkg.tar.zst"
        ));
        match run(manager(&root).args(["-Udd", "--noscriptlet"]).arg(&pkg)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match run(manager(&root).args(["-Qk", "sillok-preview"])) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let current = match manager(&root).args(["-Q", "sillok-preview"]).output() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(current.status.success());
        assert_eq!(
            current.stdout,
            format!("sillok-preview {version}-{revision}\n").as_bytes()
        );
        match run(Command::new("desktop-file-validate").arg(&entry)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        assert!(icon.is_file());
        if number == 1 {
            match cli(&root, &["vault", "create", "--kit-out", "offline.kit"]) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match cli(&root, &["note", "Packaging sentinel"]) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        let result = match cli(&root, &["query", "--text", "sentinel"]) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(String::from_utf8_lossy(&result).contains("Packaging sentinel"));
    }
    let mut before = Vec::new();
    for name in ["tasks.db", "tasks.db.keys", "offline.kit"] {
        let file = home.join(name);
        let hash = match pacman::digest(&file) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        before.push((file, hash));
    }
    match run(manager(&root).args(["-R", "--noscriptlet", "sillok-preview"])) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for name in ["sillok", "sillok-desktop", "sillok-helper", "sillok-update"] {
        assert!(!root.join("usr/bin").join(name).exists());
    }
    assert!(!entry.exists() && !icon.exists());
    for (file, hash) in before {
        let after = match pacman::digest(&file) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(after, hash);
    }
    temp.close()
}
