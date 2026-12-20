//! Xcode consumes one archive per SDK, with separate device and simulator search paths.
use super::{
    native,
    process::{copy, run},
};
use std::{fs, io, path::Path, process::Command};

pub(crate) fn stage() -> io::Result<()> {
    if !cfg!(target_os = "macos") {
        return Err(io::Error::other("Use a macOS host with Xcode for iOS"));
    }
    match native::generate("swift") {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match brand() {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    for (triple, sdk) in [
        ("aarch64-apple-ios", "device"),
        ("aarch64-apple-ios-sim", "simulator"),
    ] {
        match run(native::build().args(["--target", triple])) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let output = Path::new("target/native/apple")
            .join(sdk)
            .join("libsillok_mobile.a");
        match copy(
            Path::new("target")
                .join(triple)
                .join("debug/libsillok_mobile.a"),
            output,
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    run(Command::new("xcodegen")
        .current_dir("platform/ios")
        .arg("generate"))
}

/// The application icon must be opaque. In-app artwork retains its transparent edge.
pub(crate) fn brand() -> io::Result<()> {
    use image::imageops::{FilterType, overlay, resize};
    let root = Path::new("target/native/apple/Brand.xcassets");
    let icons = root.join("AppIcon.appiconset");
    let book = root.join("Book.imageset");
    match fs::create_dir_all(&icons) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match fs::create_dir_all(&book) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let original = match image::open("assets/brand/sillok-1280.png") {
        Ok(source) => source.into_rgba8(),
        Err(error) => return Err(io::Error::other(error)),
    };
    let mut canvas = image::RgbaImage::from_pixel(1024, 1024, image::Rgba([235, 248, 255, 255]));
    overlay(
        &mut canvas,
        &resize(&original, 964, 964, FilterType::Lanczos3),
        30,
        30,
    );
    if let Err(error) = image::DynamicImage::ImageRgba8(canvas)
        .into_rgb8()
        .save(icons.join("icon.png"))
    {
        return Err(io::Error::other(error));
    }
    match copy("assets/brand/sillok-512.png", book.join("book.png")) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let info = serde_json::json!({"version":1,"author":"xcode"});
    let app = serde_json::json!({"info":info,"images":[{"filename":"icon.png","idiom":"universal","platform":"ios","size":"1024x1024"}]});
    let artwork = serde_json::json!({"info":info,"images":[{"filename":"book.png","idiom":"universal","scale":"1x"}]});
    match fs::write(
        root.join("Contents.json"),
        serde_json::json!({"info":info}).to_string(),
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match fs::write(book.join("Contents.json"), artwork.to_string()) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    fs::write(icons.join("Contents.json"), app.to_string())
}
