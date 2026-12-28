//! Manage the sign-in window only. No password, profile path or decryption key leaves the app.

#[cfg(target_os = "linux")]
use super::linux as platform;
#[cfg(target_os = "macos")]
use super::mac as platform;
#[cfg(windows)]
use super::windows as platform;
use crate::app::{events::Message, model::App};
use iced::Task;
use sillok::storage::path::default_store_path;
use std::sync::Arc;

/// Claim the default exactly once. Later removals in OS settings must stick, including
/// deleting the XDG entry entirely. A missing or read-only profile cannot claim it.
fn initial_change(path: &std::path::Path) -> Option<bool> {
    let marker = sillok::storage::path::with_suffix(path, ".login-initialized");
    match std::fs::File::create_new(marker) {
        Ok(_) => Some(true),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => None,
        Err(error) => {
            tracing::warn!(kind=?error.kind(),"Cannot record login preference");
            None
        }
    }
}

/// The system can veto, or independently manage, a login item.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Startup {
    #[default]
    Pending,
    CustomProfile,
    Disabled,
    Enabled,
    External,
    Unavailable,
}

impl App {
    /// Serialize changes and query the actual state after every request.
    pub fn startup(&mut self, change: bool) -> Task<Message> {
        let target = match (change, self.startup) {
            (false, _) | (true, Startup::Unavailable | Startup::External) => None,
            (true, Startup::Disabled) => Some(true),
            (true, Startup::Enabled) => Some(false),
            _ => return Task::none(),
        };
        self.startup = Startup::Pending;
        let path = Arc::clone(&self.path);
        Task::perform(
            async move {
                let job = tokio::task::spawn_blocking(move || {
                    if !matches!(default_store_path(),Ok(default) if default == path.as_ref()) {
                        return Startup::CustomProfile;
                    }
                    let target = if !change
                        && !cfg!(any(test, feature = "probe"))
                        && sillok::vault::files::enrolled(&path)
                    {
                        initial_change(&path)
                    } else {
                        target
                    };
                    match platform::apply(target) {
                        Ok(state) => state,
                        Err(error) => {
                            #[cfg(windows)]
                            tracing::warn!(code = error.code().0, "Login item unavailable");
                            #[cfg(unix)]
                            tracing::warn!(kind=?error.kind(),"Login item unavailable");
                            Startup::Unavailable
                        }
                    }
                });
                match job.await {
                    Ok(status) => status,
                    Err(error) => {
                        tracing::warn!(
                            kind = if error.is_cancelled() {
                                "cancelled"
                            } else {
                                "panicked"
                            },
                            "Login operation interrupted"
                        );
                        Startup::Unavailable
                    }
                }
            },
            Message::Startup,
        )
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn deleting_a_login_item_does_not_reenable_it() -> std::io::Result<()> {
        let dir = match tempfile::tempdir() {
            Ok(v) => v,
            Err(error) => return Err(error),
        };
        let path = dir.path().join("sillok.db");
        assert_eq!(initial_change(&path), Some(true));
        assert_eq!(initial_change(&path), None);
        Ok(())
    }
}
