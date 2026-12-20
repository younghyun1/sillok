//! Per-process memory policy for small, long-lived native programs.

/// Sparse thread stacks otherwise occupy a 2 MiB page each on hosts with
/// transparent huge pages set to always. Do this before starting any workers.
pub fn small_pages() {
    if let Err(error) = rustix::thread::disable_transparent_huge_pages(true) {
        tracing::debug!(error = %error, "Cannot opt out of transparent huge pages");
    }
}
