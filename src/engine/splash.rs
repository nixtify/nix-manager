//! Pictures of what is shown while the computer starts, drawn by `plmf` if the system has it.

use std::{path::PathBuf, process::Command, time::Duration};

use anyhow::{Context, Result};

use super::{place, run};

const TOOL: &str = "plmf";

pub fn is_there() -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|folder| folder.join(TOOL).is_file())
}

/// Lets the tool draw the picture, and finds where it put it.
pub fn picture(name: &str) -> Result<PathBuf> {
    let mut command = Command::new(TOOL);
    command.args(["preview", name]).env("TERM", "dumb");
    run::clean(&mut command);
    let printed = run::read_within(command, Duration::from_secs(60))?;
    let is_picture = |path: &PathBuf| path.extension().is_some_and(|end| end == "png") && path.is_file();
    let named = printed.split_whitespace().map(PathBuf::from).find(is_picture);
    named.or_else(|| newest(name)).context("the tool did not say where it is")
}

fn newest(name: &str) -> Option<PathBuf> {
    let folder = place::cache("").parent()?.join("plmf/previews");
    let mut found = Vec::new();
    let mut folders = vec![folder];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.to_string_lossy().contains(name)
                && path.extension().is_some_and(|end| end == "png")
            {
                found.push((entry.metadata().and_then(|data| data.modified()).ok(), path));
            }
        }
    }
    found.sort();
    found.pop().map(|(_, path)| path)
}
