//! Run the same Swift XCTest cases as the iOS target against the generated host library.
use super::{
    native,
    process::{copy, run},
};
use std::{fs, io, path::Path, process::Command};

/// Isolate generated modules, fixtures, build products and linker flags from the application.
pub(crate) fn run_tests() -> io::Result<()> {
    match native::generate("swift") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let apple = Path::new("target/native/apple");
    let generated = apple.join("swift");
    let workspace = match tempfile::tempdir_in(apple) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let root = workspace.path();
    match copy(
        "platform/ios/Bridge/Package.swift",
        root.join("Package.swift"),
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let ffi = root.join("Sources/SillokCoreFFI");
    for file in ["module.modulemap", "SillokCoreFFI.h"] {
        match copy(generated.join(file), ffi.join(file)) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let sources = root.join("Sources/Sillok");
    match copy(
        generated.join("SillokCore.swift"),
        sources.join("SillokCore.swift"),
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for file in ["Civil.swift", "Presentation.swift"] {
        match copy(
            Path::new("platform/ios/Sillok").join(file),
            sources.join(file),
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match copy(
        "platform/ios/Tests/NativeTests.swift",
        root.join("Tests/SillokTests/NativeTests.swift"),
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let library = match fs::canonicalize("target/debug") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    // Both library search and runtime resolution point at the build that generated these bindings.
    match run(Command::new("swift")
        .args(["test", "--configuration", "debug", "--package-path"])
        .arg(root)
        .args(["-Xlinker", "-L", "-Xlinker"])
        .arg(&library)
        .args(["-Xlinker", "-rpath", "-Xlinker"])
        .arg(library))
    {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    workspace.close()
}
