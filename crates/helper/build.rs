//! Attach the same small icon to the Windows tray process and application.
fn main() -> std::io::Result<()> {
    #[cfg(windows)]
    if matches!(
        std::env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("windows")
    ) && std::path::Path::new("../../platform/windows/icon.rc").is_file()
    {
        // Windows installers are assembled from the workspace. A standalone
        // Cargo install uses the system executable icon.
        println!("cargo:rerun-if-changed=../../assets/brand/sillok.ico");
        println!("cargo:rerun-if-changed=../../platform/windows/icon.rc");
        if let Err(error) =
            embed_resource::compile("../../platform/windows/icon.rc", embed_resource::NONE)
                .manifest_optional()
        {
            return Err(std::io::Error::other(error.to_string()));
        }
    }

    Ok(())
}
