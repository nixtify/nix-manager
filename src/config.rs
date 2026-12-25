//! User settings, stored as TOML in the program's folder below `~/.config`.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::{NAME, paths, util};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowMode {
    /// Floats above everything, like a panel of the shell.
    #[default]
    Overlay,
    Window,
    /// Floats at one side of the screen, narrow and as high as it.
    Panel,
}

/// Where the side panel comes in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    #[default]
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    Auto,
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Corners {
    #[default]
    Auto,
    Square,
    Rounded,
    Extra,
}

/// How much of the monitor the window takes. This has nothing to do with the size of what is in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Size {
    Small,
    #[default]
    Medium,
    Large,
}

/// What the logo of NixOS is made of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Emblem {
    #[default]
    Letters,
    Pixels,
    Triangles,
    Plain,
}

/// How cards look, and how the Overview is arranged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    /// Frames with the title in their line, and more monospace.
    #[default]
    Console,
    /// Filled cards with the title above, and an Overview without a frame around the logo.
    Open,
}

/// How much the page of a job says while it runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Detail {
    #[default]
    Tidy,
    Detailed,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ui {
    pub window: WindowMode,
    pub side: Side,
    pub appearance: Appearance,
    pub corners: Corners,
    /// Size of text and controls in percent; 0 follows the monitor.
    pub scale: u32,
    pub size: Size,
    pub logo: Emblem,
    pub style: Style,
    pub jobs: Detail,
}

/// Where the configuration of the system is. Empty means that the program finds it on its own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Configuration {
    pub folder: String,
    pub host: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updates {
    /// Look for updates when the program opens and the last time is a while ago.
    pub check: bool,
    /// Work out the exact list of packages without being asked.
    pub exact: bool,
    /// Sources by name that nobody wants to hear about. The configuration does not know about this.
    pub ignored: Vec<String>,
}

impl Default for Updates {
    fn default() -> Self {
        Self { check: true, exact: true, ignored: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Generations {
    /// How many of the newest stay when old ones are removed.
    pub keep: u32,
}

impl Default for Generations {
    fn default() -> Self {
        Self { keep: 10 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Programs {
    /// Where new programs come from: the name of a channel such as "nixos-unstable", or any address that Nix knows.
    pub source: String,
}

impl Programs {
    /// Channels come from their own server. GitHub would only answer sixty questions in an hour, and a channel is
    /// always at a state that is built already.
    pub fn address(&self) -> String {
        let is_channel = !self.source.contains([':', '/', '.']) || self.source.starts_with("nixos-");
        if is_channel {
            format!("https://channels.nixos.org/{}/nixexprs.tar.xz", self.source)
        } else {
            self.source.clone()
        }
    }
}

impl Default for Programs {
    fn default() -> Self {
        Self { source: "nixos-unstable".into() }
    }
}

/// Missing settings take their default, so old files keep working.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub configuration: Configuration,
    pub updates: Updates,
    pub generations: Generations,
    pub programs: Programs,
    pub ui: Ui,
}

impl Settings {
    pub fn path() -> PathBuf {
        paths::config_dir().join("config.toml")
    }

    pub fn load() -> Result<Self> {
        Self::load_from(&Self::path())
    }

    fn load_from(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => {
                toml::from_str(&text).with_context(|| format!("Invalid settings in {}", path.display()))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).with_context(|| format!("Cannot read {}", path.display())),
        }
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path())
    }

    fn save_to(&self, path: &Path) -> Result<()> {
        if managed(path) {
            anyhow::bail!("Settings are managed by Nix, so this change only lasts until {NAME} closes");
        }
        // A typo makes the program start with the defaults. They must not wipe out what was in there.
        if path.exists() && Self::load_from(path).is_err() {
            let copy = path.with_extension("toml.bak");
            fs::copy(path, &copy).with_context(|| format!("Cannot write {}", copy.display()))?;
        }
        util::write_atomic(path, toml::to_string_pretty(self)?.as_bytes(), 0o600)
    }
}

/// Home Manager links generated files into the read-only Nix store.
fn managed(path: &Path) -> bool {
    fs::canonicalize(path).is_ok_and(|target| target.starts_with("/nix/store"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_files_use_defaults() {
        let settings: Settings = toml::from_str("[ui]\nscale = 110").unwrap();
        assert_eq!(settings.ui.scale, 110);
        assert_eq!(settings.ui.corners, Corners::Auto);
        assert_eq!((settings.generations.keep, settings.updates.check), (10, true));
    }

    #[test]
    fn unreadable_settings_are_kept() {
        let folder = std::env::temp_dir().join(format!("{NAME}-config-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("config.toml");
        fs::write(&path, "[ui]\nscale = big").unwrap();
        assert!(Settings::load_from(&path).is_err());
        Settings::default().save_to(&path).unwrap();
        assert_eq!(Settings::load_from(&path).unwrap(), Settings::default());
        assert_eq!(fs::read_to_string(folder.join("config.toml.bak")).unwrap(), "[ui]\nscale = big");
        fs::remove_dir_all(folder).unwrap();
    }
}
