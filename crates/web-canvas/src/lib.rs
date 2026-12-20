//! Synthetic-only canvas comparison. The separate browser worker owns all data and CPU-intensive work.
#![forbid(unsafe_code)]
#[cfg(target_arch = "wasm32")]
mod renderer;
