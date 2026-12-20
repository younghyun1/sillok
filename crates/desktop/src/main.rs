//! Sillok desktop, a local view of the current authorized profile.
#![cfg_attr(all(windows, not(feature = "probe")), windows_subsystem = "windows")]

#[cfg(unix)]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

mod access;
mod app;
mod controls;
mod icon;
mod login;
mod view;

fn main() -> std::process::ExitCode {
    app::bootstrap::run()
}
