//! Regenerate the iOS and Android bridges with exactly the runtime ABI version.

fn main() {
    uniffi::uniffi_bindgen_main();
}
