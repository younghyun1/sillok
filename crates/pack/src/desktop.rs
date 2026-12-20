//! A layout per host. Binaries are co-located and no credentials are embedded or distributed.
use super::process::{cargo, copy, run};
use std::{env, fs, io, path::Path, process::Command};

/// Package development binaries only. Never include unexpected leftovers from a previous run.
pub(crate) fn stage(
    gpu: bool,
    layout_only: bool,
    pacman: Option<std::num::NonZeroU32>,
    windows_gnu: bool,
) -> io::Result<()> {
    if pacman.is_some() && !cfg!(target_os = "linux") {
        return Err(io::Error::other("Arch packaging needs a Linux host"));
    }
    let (os, arch, suffix, binaries) = if windows_gnu {
        (
            "windows",
            "x86_64",
            ".exe",
            "target/x86_64-pc-windows-gnu/debug",
        )
    } else {
        (
            env::consts::OS,
            env::consts::ARCH,
            env::consts::EXE_SUFFIX,
            "target/debug",
        )
    };
    let mut build = cargo();
    build.args([
        "build",
        "--locked",
        "-p",
        "sillok",
        "-p",
        "sillok-desktop",
        "-p",
        "sillok-helper",
        "-p",
        "sillok-update",
    ]);
    if !gpu {
        build.args([
            "--no-default-features",
            "--features",
            "sillok-desktop/software,sillok-desktop/jemalloc,sillok-helper/default",
        ]);
    }
    if windows_gnu {
        build.args(["--target", "x86_64-pc-windows-gnu"]);
    }
    if os == "macos" {
        build.env("MACOSX_DEPLOYMENT_TARGET", "13.0");
    }
    match run(&mut build) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let target = Path::new("target/desktop");
    match fs::create_dir_all(target) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let staging = match tempfile::tempdir_in(target) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let (layout, bin) = match os {
        "linux" => ("linux", "bin"),
        "macos" => ("Sillok.app", "Contents/MacOS"),
        "windows" => ("msix", ""),
        _ => return Err(io::Error::other("Unknown desktop target")),
    };
    let output = staging.path().join(layout);
    for binary in ["sillok", "sillok-helper", "sillok-desktop", "sillok-update"] {
        let name = format!("{binary}{suffix}");
        match copy(
            Path::new(binaries).join(&name),
            output.join(bin).join(&name),
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match os {
        "linux" => match linux(&output) {
            Ok(_) => {}
            Err(error) => return Err(error),
        },
        "macos" => match mac(&output, staging.path()) {
            Ok(_) => {}
            Err(error) => return Err(error),
        },
        "windows" => match super::msix::stage(&output, arch) {
            Ok(_) => {}
            Err(error) => return Err(error),
        },
        _ => return Err(io::Error::other("Unknown desktop target")),
    }
    // Feed the private layout to makepkg before publishing it under a reusable path.
    if let Some(revision) = pacman {
        match super::pacman::package(&output, target, revision) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let final_dir = target.join(layout);
    if final_dir.exists() {
        match fs::rename(&final_dir, staging.path().join("previous")) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    if let Err(error) = fs::rename(&output, &final_dir) {
        let previous = staging.path().join("previous");
        if previous.exists() && fs::rename(&previous, &final_dir).is_err() {
            eprintln!("Previous package retained in {}", staging.keep().display());
        }
        return Err(error);
    }
    match staging.close() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    println!("Staged {}", final_dir.display());
    if layout_only || pacman.is_some() {
        return Ok(());
    }
    let mut package = match os {
        "linux" => {
            let mut command = Command::new("tar");
            command.args(["-czf", "sillok-linux.tar.gz", "-C", "linux", "bin", "share"]);
            command
        }
        "macos" => {
            let mut command = Command::new("ditto");
            command.args(["-c", "-k", "--keepParent", "Sillok.app", "Sillok-macos.zip"]);
            command
        }
        "windows" => return super::msix::package(target, windows_gnu),
        _ => return Err(io::Error::other("Unknown desktop target")),
    };
    run(package.current_dir(target))
}

/// A relocatable prefix for local packaging under ~/.local or /usr.
fn linux(root: &Path) -> io::Result<()> {
    match copy(
        "platform/linux/dev.cyh.Sillok.desktop",
        root.join("share/applications/dev.cyh.Sillok.desktop"),
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let icons = root.join("share/icons/hicolor");
    for size in [32, 64, 128, 192, 512] {
        match copy(
            format!("assets/brand/sillok-{size}.png"),
            icons.join(format!("{size}x{size}/apps/dev.cyh.Sillok.png")),
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    copy(
        "assets/brand/sillok.svg",
        icons.join("scalable/apps/dev.cyh.Sillok.svg"),
    )
}

/// Use one original across the high-density Windows and macOS icons.
pub(super) fn icon(source: &image::DynamicImage, size: u32, path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        match fs::create_dir_all(parent) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match source
        .resize_exact(size, size, image::imageops::FilterType::Lanczos3)
        .save(path)
    {
        Ok(()) => Ok(()),
        Err(error) => Err(io::Error::other(error)),
    }
}

pub(super) fn original() -> io::Result<image::DynamicImage> {
    match image::open("assets/brand/sillok-1280.png") {
        Ok(image) => Ok(image),
        Err(error) => Err(io::Error::other(error)),
    }
}

/// Xcode's icon utility preserves multiple NSImage resolutions inside the same bundle resource.
fn mac(root: &Path, intermediate: &Path) -> io::Result<()> {
    let app = root.join("Contents");
    let helper = app.join("MacOS/SillokReminders.app/Contents");
    match copy("platform/macos/Info.plist", app.join("Info.plist")) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match copy(
        "platform/macos/Reminders/Info.plist",
        helper.join("Info.plist"),
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let iconset = intermediate.join("Sillok.iconset");
    let source = match original() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for size in [16, 32, 128, 256, 512] {
        match icon(
            &source,
            size,
            &iconset.join(format!("icon_{size}x{size}.png")),
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        match icon(
            &source,
            2 * size,
            &iconset.join(format!("icon_{size}x{size}@2x.png")),
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    drop(source);
    match fs::create_dir_all(app.join("Resources")) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let icns = app.join("Resources/Sillok.icns");
    match run(Command::new("iconutil")
        .args(["-c", "icns", "-o"])
        .arg(&icns)
        .arg(iconset))
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match copy(&icns, helper.join("Resources/Sillok.icns")) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match fs::create_dir_all(helper.join("MacOS")) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    run(Command::new("xcrun")
        .env("MACOSX_DEPLOYMENT_TARGET", "13.0")
        .args([
            "swiftc",
            "-parse-as-library",
            "-swift-version",
            "6",
            "platform/macos/Reminders/SillokReminders.swift",
            "-o",
        ])
        .arg(helper.join("MacOS/SillokReminders")))
}
