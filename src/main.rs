mod config;
mod engine;
mod paths;
mod theme;
mod ui;
mod util;

use std::process::ExitCode;

/// Names the program's folders and how it introduces itself.
pub const NAME: &str = env!("CARGO_PKG_NAME");
/// How people read the name.
pub const TITLE: &str = "Nix Manager";
/// The same as the names of the files in `data/`.
pub const ID: &str = "io.github.nixtify.nix_manager";

fn main() -> ExitCode {
    ui::run()
}
