//! Accord core: knowledge model, analysis, derivation, search, export.
pub mod analysis;
pub mod config;
pub mod derive;
pub mod kb;
pub mod links;
pub mod search;
pub mod types;
pub mod xlsx;

pub use kb::Kb;
pub use types::*;
