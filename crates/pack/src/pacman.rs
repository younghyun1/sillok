//! Assemble an unsigned Arch package from a private Linux desktop layout.
//! The package manager owns files under /usr. Profiles and login settings stay outside it.
use super::process::run;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read},
    num::NonZeroU32,
    path::Path,
    process::Command,
};

const RECIPE: &str = include_str!("../../../platform/linux/PKGBUILD.in");

/// Arch compares 2.0.0alpha.1 below 2.0.0, while 2.0.0.alpha.1 sorts above it.
/// Accept only release and named preview versions whose ordering we can preserve.
pub(super) fn version(input: &str) -> io::Result<String> {
    let (base, suffix) = match input.split_once('-') {
        Some((base, tag @ ("alpha" | "beta" | "rc"))) => (base, tag),
        Some((base, suffix)) => match suffix.split_once('.') {
            Some(("alpha" | "beta" | "rc", n))
                if !n.is_empty() && n.bytes().all(|v| v.is_ascii_digit()) =>
            {
                (base, suffix)
            }
            _ => return Err(io::Error::other("Unsupported Arch preview version")),
        },
        None => (input, ""),
    };
    let mut numbers = base.split('.');
    for _ in 0..3 {
        if !matches!(numbers.next(), Some(n) if !n.is_empty() && n.bytes().all(|v| v.is_ascii_digit()))
        {
            return Err(io::Error::other("Invalid Arch package version"));
        }
    }
    if numbers.next().is_some() {
        return Err(io::Error::other("Invalid Arch package version"));
    }
    Ok(format!("{base}{suffix}"))
}

/// Keep hashing independent of the uncompressed debug binary sizes.
pub(super) fn digest(path: &Path) -> io::Result<String> {
    let mut file = match fs::File::open(path) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut hash = Sha256::new();
    let mut buf = [0; 64 * 1024];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hash.update(&buf[..n]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(data_encoding::HEXLOWER.encode(&hash.finalize()))
}

/// Stage in a fresh private folder. Do not run signing, installation or dependency changes.
pub(crate) fn package(layout: &Path, destination: &Path, revision: NonZeroU32) -> io::Result<()> {
    let arch = match env::consts::ARCH {
        arch @ ("x86_64" | "aarch64") => arch,
        _ => return Err(io::Error::other("Unsupported Arch package architecture")),
    };
    let version = match version(env!("CARGO_PKG_VERSION")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let temp = match tempfile::tempdir_in(destination) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let root = match temp.path().canonicalize() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let source = root.join("sillok-linux.tar");
    match run(Command::new("tar")
        .env_remove("TAR_OPTIONS")
        .arg("-cf")
        .arg(&source)
        .arg("-C")
        .arg(layout)
        .args(["bin", "share"]))
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let hash = match digest(&source) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let recipe = RECIPE
        .replace("@VERSION@", &version)
        .replace("@REVISION@", &revision.to_string())
        .replace("@ARCH@", arch)
        .replace("@DIGEST@", &hash);
    match fs::write(root.join("PKGBUILD"), recipe) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    // A preview should not inherit a personal signer or packaging output directories.
    match run(Command::new("makepkg")
        .current_dir(&root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &root)
        .env("LC_ALL", "C.UTF-8")
        .env("PACKAGER", "Sillok preview <preview@localhost.invalid>")
        .env("PKGDEST", &root)
        .env("SRCDEST", &root)
        .env("LOGDEST", &root)
        .env("BUILDDIR", &root)
        .env("PKGEXT", ".pkg.tar.zst")
        .args(["--nosign", "--nocheck", "--nocolor"]))
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let name = format!("sillok-preview-{version}-{revision}-{arch}.pkg.tar.zst");
    let package = destination.join(&name);
    match fs::rename(root.join(name), &package) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match temp.close() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    println!("Staged {}", package.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keep the suffix adjacent to the patch number, so a later stable package upgrades cleanly.
    #[test]
    fn arch_version_orders_named_previews() -> io::Result<()> {
        for (input, expected) in [
            ("2.0.0-alpha.1", "2.0.0alpha.1"),
            ("2.0.0-rc.12", "2.0.0rc.12"),
            ("2.0.0", "2.0.0"),
        ] {
            let got = match version(input) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            assert_eq!(got, expected);
        }
        for invalid in [
            "2",
            "2..0",
            "2.0.0-4",
            "2.0.0-alpha.",
            "2.0.0+local",
            "2.0.0'; id",
        ] {
            assert!(version(invalid).is_err());
        }
        Ok(())
    }

    /// Limit installed files to fixed entries in the desktop layout.
    #[test]
    fn no_profile_or_hooks() {
        assert!(RECIPE.contains("sha256sums=('@DIGEST@')"));
        assert!(!RECIPE.contains("install="));
        assert!(!RECIPE.contains("$HOME"));
        assert!(!RECIPE.contains("autostart"));
        assert!(!RECIPE.contains("cp -r"));
    }
}
