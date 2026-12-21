//! Browser storage is bounded independently of the relay's per-object limits.

/// The ceiling is a growth limit. Opening a small vault does not allocate the entire allowance.
pub const MAX_IMAGE: usize = 512 * 1024 * 1024;
/// A serialized image always ends on a SQLite page boundary.
pub const PAGE_BYTES: usize = 4096;
/// Existing browser snapshots group four SQLite pages into each authenticated block.
pub const BLOCK_BYTES: usize = PAGE_BYTES * 4;
