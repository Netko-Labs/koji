//! What generated code stands on. The compiler pastes the parts a file uses
//! into its output, so the output has no dependencies.

pub mod lanes;
pub mod maps;

pub const LANES: &str = include_str!("lanes.rs");
pub const MAPS: &str = include_str!("maps.rs");
