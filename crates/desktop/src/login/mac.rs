//! SMAppService uses the signed main bundle on macOS 13 and later.
use super::startup::Startup;
use objc2_service_management::{SMAppService, SMAppServiceStatus as State};
use std::io;

/// All Objective-C objects are retained only on this blocking thread.
pub fn apply(change: Option<bool>) -> io::Result<Startup> {
    // SAFETY: The application bundle targets macOS 13+. No pointers escape the call.
    let service = unsafe { SMAppService::mainAppService() };
    // SAFETY: The retained service remains alive for each synchronous request.
    let state = unsafe { service.status() };
    match (state, change) {
        (State::NotRegistered, Some(true)) => {
            // SAFETY: This is the caller's main app, enabled by an explicit user action.
            if unsafe { service.registerAndReturnError() }.is_err() {
                return Err(io::Error::other("Cannot enable login"));
            }
        }
        (State::Enabled, Some(false)) => {
            // SAFETY: Unregister only this retained main app service.
            if unsafe { service.unregisterAndReturnError() }.is_err() {
                return Err(io::Error::other("Cannot disable login"));
            }
        }
        _ => {}
    }
    // SAFETY: Query the same live service after the synchronous change.
    Ok(match unsafe { service.status() } {
        State::Enabled => Startup::Enabled,
        State::NotRegistered => Startup::Disabled,
        State::RequiresApproval => Startup::External,
        _ => Startup::Unavailable,
    })
}
