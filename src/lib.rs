//! Everything that the window and the terminal have in common.

pub mod config;
pub mod engine;
pub mod paths;
pub mod util;
pub mod view;

/// Names the program's folders and how it introduces itself.
pub const NAME: &str = env!("CARGO_PKG_NAME");
/// How people read the name.
pub const TITLE: &str = "Nix Manager";
