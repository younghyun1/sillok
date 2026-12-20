//! UniFFI reads the exported metadata from a host library built with the same features as the app.
use super::process::{cargo, run};
use std::{env, io, path::Path, process::Command};

pub(crate) fn build() -> Command {
    let mut cmd = cargo();
    cmd.args([
        "build",
        "--locked",
        "-p",
        "sillok-mobile",
        "--features",
        "quic",
    ]);
    cmd
}

pub(crate) fn generate(language: &str) -> io::Result<()> {
    let output = match language {
        "swift" => "target/native/apple/swift",
        "kotlin" => "target/native/android/kotlin",
        _ => return Err(io::Error::other("Unknown binding language")),
    };
    match run(&mut build()) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let name = format!(
        "{}sillok_mobile{}",
        env::consts::DLL_PREFIX,
        env::consts::DLL_SUFFIX
    );
    let library = Path::new("target/debug").join(name);
    match run(cargo()
        .args([
            "run",
            "--locked",
            "-p",
            "sillok-bindings",
            "--",
            "generate",
            "--no-format",
            "--metadata-no-deps",
            "--language",
            language,
            "--out-dir",
            output,
        ])
        .arg(library))
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    if language == "swift" {
        let root = Path::new(output);
        match super::process::copy(
            root.join("SillokCoreFFI.modulemap"),
            root.join("module.modulemap"),
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
