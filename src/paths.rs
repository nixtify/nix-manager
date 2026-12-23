//! Where the program keeps its own files.

use std::{env, path::PathBuf};

use crate::NAME;

pub fn home() -> PathBuf {
    env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

/// XDG base directories must be absolute; anything else is ignored, as the spec asks.
fn xdg(variable: &str, fallback: &str) -> PathBuf {
    env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
}

pub fn config_home() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config")
}

pub fn state_home() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state")
}

/// For things that can be found out again.
pub fn cache_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache").join(NAME)
}

/// For things that must survive but are nobody's settings.
pub fn state_dir() -> PathBuf {
    state_home().join(NAME)
}

pub fn config_dir() -> PathBuf {
    config_home().join(NAME)
}

/// Expands a leading `~/`, which people type and config files contain.
pub fn expand(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => home().join(rest),
        None if path == "~" => home(),
        None => PathBuf::from(path),
    }
}

/// The short form shown in the interface.
pub fn display(path: &std::path::Path) -> String {
    match path.strip_prefix(home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}
