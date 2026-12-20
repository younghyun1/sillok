//! Unsigned Windows packages with a shared, persistent user profile.
use super::{
    desktop::{icon, original},
    process::run,
};
use std::{fs, io, path::Path, process::Command};

/// Keep the package identity stable across architectures and preserve the registered CLI alias.
fn manifest(arch: &str) -> io::Result<String> {
    let arch = match arch {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => return Err(io::Error::other("Unsupported Windows architecture")),
    };
    Ok(include_str!("../../../platform/windows/AppxManifest.xml").replace("@ARCH@", arch))
}

/// Generate the same resources on Windows and on cross-compilation hosts.
pub(super) fn stage(root: &Path, arch: &str) -> io::Result<()> {
    let content = match manifest(arch) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match fs::write(root.join("AppxManifest.xml"), content) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let images = root.join("Assets");
    let source = match original() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for (name, size) in [("Square44", 44), ("Square150", 150), ("StoreLogo", 50)] {
        match icon(&source, size, &images.join(format!("{name}.png"))) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        for scale in [125, 150, 200, 400] {
            match icon(
                &source,
                (size * scale + 50) / 100,
                &images.join(format!("{name}.scale-{scale}.png")),
            ) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

/// Both SDK tools validate the manifest. Publish only a complete package.
pub(super) fn package(target: &Path, cross: bool) -> io::Result<()> {
    let staging = match tempfile::tempdir_in(target) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let path = staging.path().join("Sillok.msix");
    let layout = target.join("msix");
    let mut writer = if cross {
        let mut command = Command::new("makemsix");
        command.args(["pack", "-d"]).arg(layout).arg("-p");
        command
    } else {
        let mut command = Command::new("MakeAppx.exe");
        command.args(["pack", "/d"]).arg(layout).arg("/p");
        command
    };
    match run(writer.arg(&path)) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    fs::rename(&path, target.join("Sillok.msix"))
}

#[cfg(test)]
mod tests {
    use super::manifest;
    use std::io;

    /// Uninstall normally clears app data owned by an MSIX package. The vault must survive.
    #[test]
    fn persistent_profile_and_console_alias() -> io::Result<()> {
        let restricted = "http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities";
        let win10 = "http://schemas.microsoft.com/appx/manifest/desktop/windows10/6";
        let win11 = "http://schemas.microsoft.com/appx/manifest/virtualization/windows10";
        let uap = "http://schemas.microsoft.com/appx/manifest/uap/windows10/5";
        let console = "http://schemas.microsoft.com/appx/manifest/desktop/windows10/4";
        for (arch, expected) in [("x86_64", "x64"), ("aarch64", "arm64")] {
            let xml = match manifest(arch) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let doc = match roxmltree::Document::parse(&xml) {
                Ok(value) => value,
                Err(error) => return Err(io::Error::other(error)),
            };
            let root = doc.root_element();
            assert!(root.children().any(|n| n.has_tag_name("Identity")
                && n.attribute("ProcessorArchitecture") == Some(expected)));
            assert!(
                root.descendants()
                    .any(|n| n.has_tag_name((restricted, "Capability"))
                        && n.attribute("Name") == Some("unvirtualizedResources"))
            );
            assert!(
                root.descendants()
                    .any(|n| n.has_tag_name((win10, "FileSystemWriteVirtualization"))
                        && n.text() == Some("disabled"))
            );
            let mut excluded = root
                .descendants()
                .filter(|n| n.has_tag_name((win11, "ExcludedDirectory")));
            assert_eq!(
                excluded.next().and_then(|n| n.text()),
                Some(r"$(KnownFolder:LocalAppData)\sillok")
            );
            assert!(excluded.next().is_none());
            assert!(
                !root
                    .descendants()
                    .any(|n| n.has_tag_name("RegistryWriteVirtualization"))
            );
            assert!(root.descendants().any(|n| {
                n.has_tag_name((uap, "Extension"))
                    && n.attribute("Category") == Some("windows.appExecutionAlias")
                    && n.attribute("Executable") == Some("sillok.exe")
                    && n.children().any(|c| {
                        c.has_tag_name((uap, "AppExecutionAlias"))
                            && c.attribute((console, "Subsystem")) == Some("console")
                            && c.children().any(|a| {
                                a.has_tag_name((uap, "ExecutionAlias"))
                                    && a.attribute("Alias") == Some("sillok.exe")
                            })
                    })
            }));
        }
        assert!(manifest("unsupported").is_err());
        Ok(())
    }
}
