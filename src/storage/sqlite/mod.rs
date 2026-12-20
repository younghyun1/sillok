#[cfg(not(target_arch = "wasm32"))]
mod audit;
#[cfg(not(target_arch = "wasm32"))]
pub mod doctor;
pub mod events;
mod identifiers;
#[cfg(not(target_arch = "wasm32"))]
pub mod lookup;
pub mod meta;
#[cfg(not(target_arch = "wasm32"))]
pub mod migrate;
#[cfg(not(target_arch = "wasm32"))]
pub mod open;
#[cfg(not(target_arch = "wasm32"))]
pub mod reads;
#[cfg(not(target_arch = "wasm32"))]
pub mod rebuild;
#[cfg(not(target_arch = "wasm32"))]
pub mod recent;
pub mod records;
pub mod schema;
pub mod writes;
