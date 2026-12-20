#[cfg(target_os = "macos")]
pub mod apple;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
pub mod microsoft;
#[cfg(target_os = "linux")]
pub(crate) mod session;
#[cfg(target_os = "linux")]
mod tray;
#[cfg(windows)]
pub mod win_clock;
#[cfg(windows)]
pub(crate) mod win_privacy;
#[cfg(windows)]
pub(crate) mod win_pump;
#[cfg(windows)]
pub mod win_session;
#[cfg(all(windows, test))]
mod win_tests;
