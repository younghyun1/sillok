//! Fail the Android link if any runtime symbol would first fail at app startup.
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if matches!(
        std::env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("android")
    ) {
        println!("cargo::rustc-link-arg-cdylib=-Wl,-z,defs");
    }
}
