//! Target the same minimum Android API as the Compose app. Retain target-specific host tools.
use super::{
    native,
    process::{copy, run},
};
use std::{
    env, io,
    path::{Path, PathBuf},
};

/// Android 17 supports native TLS and 16 KiB pages on both packaged ABIs.
const ANDROID_API: u8 = 37;

pub(crate) fn stage() -> io::Result<()> {
    let ndk = match env::var_os("ANDROID_NDK_HOME") {
        Some(value) => PathBuf::from(value),
        None => match env::var_os("ANDROID_HOME") {
            Some(sdk) => PathBuf::from(sdk).join("ndk/30.0.16248370"),
            None => return Err(io::Error::other("Set ANDROID_NDK_HOME or ANDROID_HOME")),
        },
    };
    let prebuilt = match env::consts::OS {
        "linux" => "linux-x86_64",
        "macos" => "darwin-x86_64",
        "windows" => "windows-x86_64",
        _ => return Err(io::Error::other("Android NDK host not supported")),
    };
    let bin = ndk
        .join("toolchains/llvm/prebuilt")
        .join(prebuilt)
        .join("bin");
    if !bin.is_dir() {
        return Err(io::Error::other("Android NDK 30 toolchain missing"));
    }
    match native::generate("kotlin") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for (triple, arch) in [
        ("aarch64-linux-android", "arm64-v8a"),
        ("x86_64-linux-android", "x86_64"),
    ] {
        match jni(&bin, triple, arch) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn jni(bin: &Path, triple: &str, arch: &str) -> io::Result<()> {
    let name = triple.replace('-', "_");
    let tool = |tool: &str| bin.join(format!("llvm-{tool}{}", env::consts::EXE_SUFFIX));
    let driver = if cfg!(windows) { ".cmd" } else { "" };
    let cc = bin.join(format!("{triple}{ANDROID_API}-clang{driver}"));
    let cxx = bin.join(format!("{triple}{ANDROID_API}-clang++{driver}"));
    match run(native::build()
        .args(["--target", triple])
        .env(format!("CC_{name}"), &cc)
        .env(format!("CXX_{name}"), cxx)
        .env(format!("AR_{name}"), tool("ar"))
        .env(format!("RANLIB_{name}"), tool("ranlib"))
        .env(
            format!("CARGO_TARGET_{}_LINKER", name.to_ascii_uppercase()),
            cc,
        )) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let target = Path::new("target/native/android/jniLibs")
        .join(arch)
        .join("libsillok_mobile.so");
    copy(
        Path::new("target")
            .join(triple)
            .join("debug/libsillok_mobile.so"),
        target,
    )
}
#[cfg(test)]
mod tests {
    use super::ANDROID_API;

    /// Refuse to ship a Java manifest advertising a different ABI floor from libSillok.
    #[test]
    fn aligned_sdk_floor() {
        let app = include_str!("../../../platform/android/app/build.gradle.kts");
        let level = format!("val androidApi = {ANDROID_API}");
        for line in [
            level.as_str(),
            "minSdk = androidApi",
            "targetSdk = androidApi",
        ] {
            assert!(app.lines().any(|value| value.trim() == line));
        }
    }
}
