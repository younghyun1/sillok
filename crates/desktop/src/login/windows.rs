//! The MSIX declares a disabled-by-default full-trust desktop StartupTask.
use super::startup::Startup;
use windows::{
    ApplicationModel::{StartupTask, StartupTaskState as State},
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::{HSTRING, Result},
};

/// No async thread hopping while the worker owns its WinRT apartment.
pub fn apply(change: Option<bool>) -> Result<Startup> {
    // SAFETY: the apartment is confined to this blocking thread and paired below.
    match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let result = update(change);
    // SAFETY: update has dropped all WinRT objects prior to returning.
    unsafe { RoUninitialize() };
    result
}

/// Packaged desktop applications use the system Startup Apps list for consent overrides.
fn update(change: Option<bool>) -> Result<Startup> {
    let pending = match StartupTask::GetAsync(&HSTRING::from("SillokLogin")) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let task = match pending.join() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let state = match task.State() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match (change, state) {
        (Some(true), State::Disabled) => {
            let request = match task.RequestEnableAsync() {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            match request.join() {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        (Some(false), State::Enabled) => match task.Disable() {
            Ok(_) => {}
            Err(error) => return Err(error),
        },
        _ => {}
    }
    let state = match task.State() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(match state {
        State::Enabled => Startup::Enabled,
        State::Disabled => Startup::Disabled,
        _ => Startup::External,
    })
}
