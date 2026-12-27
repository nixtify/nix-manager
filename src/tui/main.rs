//! The same as the window for a terminal, also one without a desktop. It works with the same engine, writes the same
//! files and leaves the same records, so both can be used side by side.

mod app;
mod generations;
mod job;
mod list;
mod look;
mod menu;
mod programs;
mod start;
mod system;
mod updates;

use std::{
    env,
    io::{self, IsTerminal},
    process::ExitCode,
};

use nix_manager::{TERMINAL, config, engine, paths, util, view};

const HELP: &str = "\
Programs, switches, updates and generations of a NixOS system that is built from a flake.

nix-manager-tui                   the configuration of this computer
nix-manager-tui FOLDER[#NAME]     another one, such as ~/nixos#desk
nix-manager-tui --help            this text
nix-manager-tui --version         the version";

fn main() -> ExitCode {
    let mut arguments = env::args().skip(1);
    let place = match (arguments.next().as_deref(), arguments.next()) {
        (None, _) => None,
        (Some("--help" | "-h"), _) => return say(HELP),
        (Some("--version" | "-V"), _) => return say(&format!("{TERMINAL} {}", env!("CARGO_PKG_VERSION"))),
        (Some(place), None) if !place.starts_with('-') => Some(place.to_string()),
        _ => return fail(HELP),
    };
    if !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        return fail("This only works in a terminal.");
    }
    match app::run(place) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => fail(&format!("{error:#}")),
    }
}

fn say(text: &str) -> ExitCode {
    println!("{text}");
    ExitCode::SUCCESS
}

fn fail(text: &str) -> ExitCode {
    eprintln!("{text}");
    ExitCode::FAILURE
}
