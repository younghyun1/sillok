//! Short CLI calls do no logging work unless a diagnostic or explicit filter requires it.

pub use sillok_logging::{Guard, LOG_ENV, Role, clear, initialize, snapshot};
use std::sync::Once;

static INIT: Once = Once::new();

/// A legacy command can also run inside the helper. Respect the process owner.
pub fn ensure() {
    INIT.call_once(|| {
        if !sillok_logging::installed() {
            drop(initialize(Role::Cli));
        }
    });
}

/// Keep the ordinary CLI path free of subscriber, queue and thread initialization.
pub fn ensure_if_requested() {
    if std::env::var_os(LOG_ENV).is_some() {
        ensure();
    }
}

/// Apply the memory policy before creating any threads and report failures once logging is ready.
pub fn desktop(role: Role) -> Guard {
    #[cfg(target_os = "linux")]
    let result = crate::local::memory::small_pages();
    let guard = initialize(role);
    #[cfg(target_os = "linux")]
    if let Err(error) = result {
        tracing::debug!(
            code = error.raw_os_error(),
            "Cannot opt out of transparent huge pages"
        );
    }
    guard
}
