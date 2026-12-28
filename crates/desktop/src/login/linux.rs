//! Write an XDG autostart entry once per default installation, never through a shell.

use super::startup::Startup;
use directories::BaseDirs;
use std::{
    env, fs,
    io::{self, Write},
    path::Path,
};

/// The key-file parser consumes one escape level before Exec quoting and field expansion.
fn desktop_entry(executable: &Path) -> io::Result<String> {
    let source = match executable.to_str() {
        Some(path)
            if executable.is_absolute()
                && !path.contains(char::is_control)
                && !path.contains('=') =>
        {
            path
        }
        _ => {
            return Err(io::Error::other(
                "Path cannot be represented in an XDG entry",
            ));
        }
    };
    let mut quoted = String::with_capacity(source.len() + 8);
    for c in source.chars() {
        match c {
            '\\' => quoted.push_str("\\\\\\\\"),
            '"' | '$' | '\u{60}' => {
                quoted.push_str("\\\\");
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            other => quoted.push(other),
        }
    }
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName=Sillok\nIcon=dev.cyh.Sillok\nExec=\"{quoted}\"\nTerminal=false\nX-Sillok-Login=true\n"
    ))
}

/// Leave overrides, symlinks and entries with additional arguments untouched.
fn configure(path: &Path, source: &str, change: Option<bool>) -> io::Result<Startup> {
    let enabled = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() && metadata.len() == source.len() as u64 => {
            let value = match fs::read(path) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if value != source.as_bytes() {
                return Ok(Startup::External);
            }
            true
        }
        Ok(_) => return Ok(Startup::External),
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    match change {
        Some(true) if !enabled => {
            let parent = match path.parent() {
                Some(value) => value,
                None => return Err(io::Error::other("Missing XDG directory")),
            };
            match fs::create_dir_all(parent) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            let mut entry = match tempfile::NamedTempFile::new_in(parent) {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match entry.write_all(source.as_bytes()) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match entry.as_file().sync_all() {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match entry.persist_noclobber(path) {
                Ok(file) => drop(file),
                Err(error) => return Err(error.error),
            }
            configure(path, source, None)
        }
        Some(false) if enabled => {
            match fs::remove_file(path) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            configure(path, source, None)
        }
        _ => Ok(if enabled {
            Startup::Enabled
        } else {
            Startup::Disabled
        }),
    }
}

/// Autostart uses the per-user XDG config directory, independent of the data directory.
pub fn apply(change: Option<bool>) -> io::Result<Startup> {
    let dirs = match BaseDirs::new() {
        Some(v) => v,
        None => return Err(io::Error::other("Missing config directory")),
    };
    let executable = match env::current_exe() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let text = match desktop_entry(&executable) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    configure(
        &dirs.config_dir().join("autostart/dev.cyh.Sillok.desktop"),
        &text,
        change,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn handles_reserved_characters_and_rejects_controls() -> io::Result<()> {
        let entry = match desktop_entry(Path::new("/opt/A b%f/te$st\"")) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert!(entry.contains("Exec=\"/opt/A b%%f/te\\\\$st\\\\\"\"\n"));
        assert!(desktop_entry(Path::new("/opt/app\nHidden=false")).is_err());
        assert!(desktop_entry(Path::new("app")).is_err());
        Ok(())
    }
    #[test]
    fn never_removes_an_overridden_entry() -> io::Result<()> {
        let folder = match tempfile::tempdir() {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let path = folder.path().join("app.desktop");
        let entry = match desktop_entry(Path::new("/bin/sillok-desktop")) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(configure(&path, &entry, None).ok(), Some(Startup::Disabled));
        assert_eq!(
            configure(&path, &entry, Some(true)).ok(),
            Some(Startup::Enabled)
        );
        assert_eq!(
            configure(&path, &entry, Some(false)).ok(),
            Some(Startup::Disabled)
        );
        match fs::write(&path, b"Hidden=true\n") {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        for choice in [true, false] {
            assert_eq!(
                configure(&path, &entry, Some(choice)).ok(),
                Some(Startup::External)
            );
        }
        let actual = match fs::read(path) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(actual, b"Hidden=true\n");
        Ok(())
    }
}
