//! The window.

mod theme;
mod ui;

use std::process::ExitCode;

use nix_manager::{NAME, TERMINAL, TITLE, config, engine, paths, util, view};

/// The same as the names of the files in `data/`.
pub const ID: &str = "io.github.nixtify.nix_manager";

fn main() -> ExitCode {
    ui::run()
}
