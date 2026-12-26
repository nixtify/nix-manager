//! User settings, stored as TOML in the program's folder below `~/.config`.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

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
    /// Pages that are left out of the navigation, by name.
    pub hidden: Vec<String>,
}

impl Ui {
    pub fn hides(&self, page: &str) -> bool {
        self.hidden.iter().any(|one| one.eq_ignore_ascii_case(page))
    }

    pub fn hide(&mut self, page: &str, is_hidden: bool) {
        self.hidden.retain(|one| !one.eq_ignore_ascii_case(page));
        if is_hidden {
            self.hidden.push(page.to_lowercase());
        }
    }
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
    /// Where programs only for this user come from: the name of a channel such as "nixos-unstable", or any address that
    /// Nix knows. Empty for the channel of the configuration.
    pub source: String,
    /// Icons and screenshots, which come from the search page of NixOS.
    pub pictures: bool,
}

impl Programs {
    /// The address of what somebody has chosen, if that is something else than the channel of the configuration.
    pub fn address(&self) -> Option<String> {
        let is_channel = !self.source.contains([':', '/', '.']) || self.source.starts_with("nixos-");
        match &*self.source {
            "" => None,
            source if is_channel => Some(channel_address(source)),
            source => Some(source.into()),
        }
    }
}

impl Default for Programs {
    fn default() -> Self {
        Self { source: String::new(), pictures: true }
    }
}

/// Channels come from their own server. GitHub would only answer sixty questions in an hour, and a channel is always at
/// a state that is built already.
pub fn channel_address(channel: &str) -> String {
    format!("https://channels.nixos.org/{channel}/nixexprs.tar.xz")
}

/// What is remembered of a job, and who hears of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Jobs {
    /// How much the page of a job says while it runs.
    pub detail: Detail,
    /// For how many days a job is remembered. 0 is forever.
    pub keep: u32,
    /// Say in a notification how a job ended if nobody looks at the window.
    pub notify: bool,
    /// Leave everything out of a report that says who asks.
    pub nameless: bool,
}

impl Default for Jobs {
    fn default() -> Self {
        Self { detail: Detail::default(), keep: 30, notify: true, nameless: true }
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
    pub jobs: Jobs,
    pub ui: Ui,
}

/// What is in the file and does nothing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mistakes {
    /// Why the file as a whole cannot be read.
    pub file: Option<String>,
    /// Values that a setting cannot have, by its name, such as "ui.scale".
    pub values: BTreeMap<String, String>,
    /// Names that no setting has.
    pub unknown: Vec<String>,
}

impl Mistakes {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        paths::config_dir().join("config.toml")
    }

    /// Whether the file comes from a configuration. Then nothing can be saved in it.
    pub fn is_managed() -> bool {
        managed(&Self::path())
    }

    /// Reads the file as far as that is possible. One wrong value does not take the others with it.
    pub fn load() -> (Self, Mistakes) {
        Self::load_from(&Self::path())
    }

    fn load_from(path: &Path) -> (Self, Mistakes) {
        match fs::read_to_string(path) {
            Ok(text) => Self::read(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Default::default(),
            Err(error) => Self::unreadable(error.to_string()),
        }
    }

    fn unreadable(reason: String) -> (Self, Mistakes) {
        (Self::default(), Mistakes { file: Some(reason), ..Mistakes::default() })
    }

    fn read(text: &str) -> (Self, Mistakes) {
        let file: Table = match text.parse() {
            Ok(file) => file,
            Err(error) => return Self::unreadable(spot(text, &error)),
        };
        let known = Table::try_from(Self::default()).unwrap_or_default();
        let (mut good, mut mistakes) = (Table::new(), Mistakes::default());
        for (section, content) in file {
            let (Some(Value::Table(settings)), Value::Table(content)) = (known.get(&section), content) else {
                mistakes.unknown.push(section);
                continue;
            };
            for (name, value) in content {
                let full = format!("{section}.{name}");
                if !settings.contains_key(&name) {
                    mistakes.unknown.push(full);
                    continue;
                }
                // Each one alone, to find out which of them is wrong.
                let alone = Table::from_iter([(name.clone(), value.clone())]);
                let alone = Table::from_iter([(section.clone(), Value::Table(alone))]);
                if alone.try_into::<Self>().is_err() {
                    let text = value.as_str().map_or_else(|| value.to_string(), str::to_string);
                    mistakes.values.insert(full, text);
                } else if let Value::Table(all) =
                    good.entry(section.clone()).or_insert_with(|| Value::Table(Table::new()))
                {
                    all.insert(name, value);
                }
            }
        }
        (good.try_into().unwrap_or_default(), mistakes)
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path())
    }

    fn save_to(&self, path: &Path) -> Result<()> {
        if managed(path) {
            anyhow::bail!("Settings are managed by Nix, so this change only lasts until {NAME} closes");
        }
        // What the program does not understand is not in here. That must not wipe out what somebody wrote.
        if !Self::load_from(path).1.is_empty() {
            let copy = path.with_extension("toml.bak");
            fs::copy(path, &copy).with_context(|| format!("Cannot write {}", copy.display()))?;
        }
        util::write_atomic(path, toml::to_string_pretty(self)?.as_bytes(), 0o600)
    }
}

/// What is wrong with a text, and in which line.
fn spot(text: &str, error: &toml::de::Error) -> String {
    let line = error.span().map(|span| text[..span.start.min(text.len())].lines().count().max(1));
    let line = line.map(|line| format!(" in line {line}")).unwrap_or_default();
    format!("{}{line}", error.message())
}

/// Home Manager links generated files into the read-only Nix store.
fn managed(path: &Path) -> bool {
    fs::canonicalize(path).is_ok_and(|target| target.starts_with("/nix/store"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::Scratch;

    #[test]
    fn partial_files_use_defaults() {
        let settings: Settings = toml::from_str("[ui]\nscale = 110").unwrap();
        assert_eq!(settings.ui.scale, 110);
        assert_eq!(settings.ui.corners, Corners::Auto);
        assert_eq!((settings.generations.keep, settings.updates.check), (10, true));
    }

    #[test]
    fn a_wrong_value_is_alone() {
        let (settings, mistakes) = Settings::read(
            "[ui]\nscale = \"big\"\nsize = \"large\"\nscal = 1\n[updates]\ncheck = false\n[x]\ny = 1",
        );
        assert_eq!((settings.ui.scale, settings.ui.size, settings.updates.check), (0, Size::Large, false));
        assert_eq!(mistakes.values, BTreeMap::from([("ui.scale".into(), "big".into())]));
        assert_eq!((mistakes.unknown, mistakes.file), (vec!["ui.scal".into(), "x".into()], None));
        let (settings, mistakes) = Settings::read("ui = 3\n[jobs]\nkeep = 7");
        assert_eq!((settings.jobs.keep, mistakes.unknown), (7, vec!["ui".into()]));
    }

    #[test]
    fn a_broken_file_says_where() {
        let (settings, mistakes) = Settings::read("[ui]\nscale = 110\nsize = = 3");
        assert_eq!(settings, Settings::default());
        assert!(mistakes.file.unwrap().ends_with(" in line 3"));
        assert!(Settings::read("").1.is_empty());
        assert!(Settings::load_from(Path::new("/nowhere/config.toml")).1.is_empty());
    }

    #[test]
    fn pages_go_and_come_back() {
        let mut ui = Ui { hidden: vec!["Programs".into(), "later".into()], ..Ui::default() };
        assert!(ui.hides("programs") && !ui.hides("System"));
        ui.hide("System", true);
        ui.hide("System", true);
        ui.hide("Programs", false);
        assert_eq!(ui.hidden, ["later", "system"]);
    }

    #[test]
    fn everything_that_is_written_can_be_read() {
        let mut settings = Settings::default();
        settings.ui.hidden = vec!["programs".into()];
        settings.updates.ignored = vec!["nixpkgs".into()];
        assert_eq!(
            Settings::read(&toml::to_string_pretty(&settings).unwrap()),
            (settings, Mistakes::default())
        );
    }

    #[test]
    fn what_somebody_wrote_is_kept() {
        let folder = Scratch::new("kept");
        let path = folder.0.join("config.toml");
        let copy = folder.0.join("config.toml.bak");
        fs::write(&path, "[ui]\nscale = \"big\"").unwrap();
        Settings::default().save_to(&path).unwrap();
        assert_eq!(Settings::load_from(&path), Default::default());
        assert_eq!(fs::read_to_string(&copy).unwrap(), "[ui]\nscale = \"big\"");
        fs::remove_file(&copy).unwrap();
        Settings::default().save_to(&path).unwrap();
        assert!(!copy.exists());
    }
}
