#![forbid(unsafe_code)]

//! # crystal-core
//!
//! Pure-Rust crystallography kernel for **crystal for mini v1.0.0**.
//!
//! The kernel is deliberately dependency-free and performs no network access,
//! no process spawning and no implicit file-system traversal. Parsers treat all
//! input as untrusted data and enforce explicit size and site-count limits.

pub mod analysis;
pub mod bonding;
pub mod cell;
pub mod elements;
pub mod elements_data;
pub mod library;
pub mod math;
pub mod parsers;
pub mod scene;
pub mod spacegroup_data;
pub mod structure;
pub mod symmetry;
pub mod text;
pub mod topology;

pub use analysis::*;
pub use bonding::*;
pub use cell::*;
pub use elements::*;
pub use library::*;
pub use math::*;
pub use parsers::*;
pub use scene::*;
pub use structure::*;
pub use symmetry::*;
pub use text::*;
pub use topology::*;

/// Product identity constants shared by the GUI, CLI and tests.
pub const PRODUCT_NAME: &str = "crystal for mini";
pub const PRODUCT_VERSION: &str = "1.0.0";
pub const PRODUCT_TAGLINE: &str = "A secure, native Rust crystallography workstation";
