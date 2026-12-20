//! Sillok desktop, a local view of the current authorized profile.
#![cfg_attr(all(windows, not(feature = "probe")), windows_subsystem = "windows")]

#[cfg(all(unix, feature = "jemalloc"))]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

mod access;
mod app;
mod controls;
mod icon;
mod login;
mod view;

fn main() -> std::process::ExitCode {
    let _logs = sillok::logging::desktop(sillok::logging::Role::Desktop);
    app::bootstrap::run()
}
