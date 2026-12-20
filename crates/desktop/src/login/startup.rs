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
