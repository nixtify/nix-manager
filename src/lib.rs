//! Everything that the window and the terminal have in common.

pub mod config;
pub mod engine;
pub mod paths;
pub mod util;
pub mod view;

/// Names the program's folders and how it introduces itself.
pub const NAME: &str = env!("CARGO_PKG_NAME");
/// The program that shows the same in a terminal.
pub const TERMINAL: &str = "nix-manager-tui";
/// How people read the name.
pub const TITLE: &str = "Nix Manager";
