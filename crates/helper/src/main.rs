//! Persistent profile owner with no renderer or web server.
mod credentials;
mod event;
mod ipc;
mod owner;
mod platform;
mod privacy;
mod runtime;
mod scheduler;

#[cfg(all(unix, feature = "jemalloc"))]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

/// Report startup to the invoking client without exposing credentials or private task text.
fn main() -> std::process::ExitCode {
    let _logs = sillok::logging::desktop(sillok::logging::Role::Helper);
    runtime::main()
}
