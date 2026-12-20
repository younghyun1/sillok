//! The glyph atlas needs just the public cache type with an explicit hasher.
//! Use the upstream implementation that includes the RUSTSEC-2026-0253 fix.
pub use current::LruCache;
