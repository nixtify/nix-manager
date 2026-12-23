//! The switches of the configuration: features, desktop and kernel. They are lines in `features.nix`, and only those
//! lines are ever changed, in the same way as `nxctl` does it.

use std::{collections::BTreeMap, fs, path::PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::place::{self, Place};
use crate::{paths, util};

const CATALOG: &str = "/etc/nxctl/catalog.json";

pub const KERNEL: &str = "kernel";
pub const COMPOSITORS: &str = "desktop.compositors";
pub const SESSION: &str = "desktop.session";
pub const SHELL: &str = "desktop.shell";
pub const SPLASH: &str = "plymouth.theme";

/// Settings that are a text, and how they are written in the file.
const TEXTS: [(&str, &str); 4] = [
    (KERNEL, "my.kernel"),
    (SESSION, "my.desktop.defaultSession"),
    (SHELL, "my.desktop.shell"),
    (SPLASH, "my.features.plymouth.theme"),
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Switch(bool),
    Text(String),
    List(Vec<String>),
}

impl Value {
    pub fn text(&self) -> String {
        match self {
            Self::Switch(true) => "On".into(),
            Self::Switch(false) => "Off".into(),
            Self::Text(text) => text.clone(),
            Self::List(list) => list.join(", "),
        }
    }
}

pub type Values = BTreeMap<String, Value>;

/// When a change is felt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effect {
    #[default]
    Now,
    Relogin,
    Reboot,
}

/// What the system says about its own switches.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Catalog {
    pub categories: Vec<String>,
    pub features: Vec<Feature>,
    pub choices: Choices,
    pub current: Values,
    /// Sources that belong together, for updates.
    pub update_groups: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Feature {
    pub name: String,
    pub category: String,
    pub description: String,
    pub effect: Effect,
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Part {
    pub name: String,
    pub description: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Choices {
    pub kernel: Vec<String>,
    pub compositors: Vec<String>,
    pub shells: Vec<String>,
    pub plymouth_themes: Vec<String>,
}

impl Catalog {
    pub fn read() -> Option<Self> {
        place::recall(CATALOG.as_ref())
    }

    pub fn effect(&self, key: &str) -> Effect {
        match key {
            KERNEL => Effect::Reboot,
            _ if key.starts_with("plymouth") => Effect::Reboot,
            _ if key.starts_with("desktop.") => Effect::Relogin,
            _ => {
                let name = key.split('.').next().unwrap_or(key);
                self.features.iter().find(|one| one.name == name).map(|one| one.effect).unwrap_or_default()
            }
        }
    }
}

pub fn file(place: &Place) -> PathBuf {
    place.folder.join("hosts").join(&place.host).join("features.nix")
}

pub fn read(place: &Place) -> Result<Values> {
    let path = file(place);
    let text = fs::read_to_string(&path).with_context(|| format!("Cannot read {}", paths::display(&path)))?;
    Ok(parse(&text).0)
}

/// What a line sets: its key, its value, and where in the line the value is.
fn setting(line: &str) -> Option<(String, Value, std::ops::Range<usize>)> {
    let name = line.trim_start();
    let equals = line.find('=')?;
    let path = line[..equals].trim();
    if name.starts_with('#') || path.contains(char::is_whitespace) {
        return None;
    }
    let after = &line[equals + 1..];
    let start = equals + 1 + (after.len() - after.trim_start().len());
    let end = |stop: &str| line[start..].find(stop).map(|at| start + at);
    if let Some(key) = path.strip_prefix("my.features.").and_then(|path| path.strip_suffix(".enable")) {
        let is_name = |part: &str| {
            part.starts_with(|letter: char| letter.is_ascii_lowercase() || letter.is_ascii_digit())
                && part.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        };
        let range = start..end(";")?;
        let is_on = match line[range.clone()].trim_end() {
            "true" => true,
            "false" => false,
            _ => return None,
        };
        let is_known = key.split('.').count() <= 2 && key.split('.').all(is_name);
        let range = range.start..range.start + if is_on { 4 } else { 5 };
        return is_known.then(|| (key.to_string(), Value::Switch(is_on), range));
    }
    if path == "my.desktop.compositors" {
        let range = start..end("]")? + 1;
        let list = line[range.clone()].strip_prefix('[')?;
        let list = list.split('"').skip(1).step_by(2).map(str::to_string).collect();
        return Some((COMPOSITORS.into(), Value::List(list), range));
    }
    let (key, _) = TEXTS.iter().find(|(_, written)| *written == path)?;
    let text = line[start..].strip_prefix('"')?;
    let length = text.find('"')?;
    Some(((*key).into(), Value::Text(text[..length].into()), start..start + length + 2))
}

/// All settings in the file, and how often each of them is there.
fn parse(text: &str) -> (Values, BTreeMap<String, usize>) {
    let (mut values, mut counts) = (Values::new(), BTreeMap::new());
    for (key, value, _) in text.lines().filter_map(setting) {
        *counts.entry(key.clone()).or_default() += 1;
        values.insert(key, value);
    }
    (values, counts)
}

/// The file with new values. Every other letter stays as it is.
fn render(text: &str, changes: &Values) -> Result<String> {
    let counts = parse(text).1;
    if let Some(key) = changes.keys().find(|key| counts.get(*key).is_some_and(|count| *count > 1)) {
        bail!("{key} is set more than once in features.nix");
    }
    let written = |value: &Value| -> Result<String> {
        let quoted = |name: &String| {
            let is_plain = |letter: char| letter.is_ascii_alphanumeric() || "-_.".contains(letter);
            if name.is_empty() || !name.chars().all(is_plain) {
                bail!("“{name}” is not a name");
            }
            Ok(format!("\"{name}\""))
        };
        Ok(match value {
            Value::Switch(is_on) => is_on.to_string(),
            Value::Text(text) => quoted(text)?,
            Value::List(list) => {
                format!("[ {} ]", list.iter().map(quoted).collect::<Result<Vec<_>>>()?.join(" "))
            }
        })
    };
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let mut missing: Vec<&String> = Vec::new();
    for (key, value) in changes {
        let found = lines.iter_mut().find_map(|line| {
            let (found, _, range) = setting(line)?;
            (found == *key).then_some((line, range))
        });
        match found {
            Some((line, range)) => line.replace_range(range, &written(value)?),
            None => missing.push(key),
        }
    }
    for key in missing {
        let group = key.split('.').next().unwrap_or(key);
        let Value::Switch(is_on) = changes[key] else { bail!("{key} is missing in features.nix") };
        let is_near = |line: &String| {
            setting(line).is_some_and(|(found, value, _)| {
                matches!(value, Value::Switch(_)) && found.split('.').next() == Some(group)
            })
        };
        let Some(last) = lines.iter().rposition(is_near).filter(|_| key.contains('.')) else {
            bail!("{key} is missing in features.nix");
        };
        let indent: String = lines[last].chars().take_while(|letter| letter.is_whitespace()).collect();
        lines.insert(last + 1, format!("{indent}my.features.{key}.enable = {is_on};"));
    }
    Ok(lines.join("\n"))
}

/// Some choices only work together. This says which others change with one, and why.
pub fn settle(values: &mut Values) -> Vec<String> {
    let mut notes = Vec::new();
    let Some(Value::List(compositors)) = values.get(COMPOSITORS).cloned() else { return notes };
    let Some(first) = compositors.first() else { return notes };
    let is = |values: &Values, key: &str, allowed: &dyn Fn(&str) -> bool| match values.get(key) {
        Some(Value::Text(text)) => allowed(text),
        _ => true,
    };
    if !is(values, SESSION, &|session| compositors.iter().any(|one| one == session)) {
        values.insert(SESSION.into(), Value::Text(first.clone()));
        notes.push(format!("{first} is now the default session"));
    }
    if compositors != ["hyprland"] && !is(values, SHELL, &|shell| shell != "caelestia") {
        values.insert(SHELL.into(), Value::Text("noctalia".into()));
        notes.push("The shell is now noctalia, because caelestia needs Hyprland alone".into());
    }
    notes
}

/// A change to the file that can be taken back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    pub path: PathBuf,
    pub before: String,
    pub after: String,
}

fn note() -> PathBuf {
    paths::state_dir().join("edit.json")
}

impl Edit {
    /// Writes the new values, after making sure that they can be taken back even if the computer stops right now.
    pub fn make(place: &Place, changes: &Values) -> Result<Self> {
        let path = file(place);
        let before =
            fs::read_to_string(&path).with_context(|| format!("Cannot read {}", paths::display(&path)))?;
        let edit = Self { after: render(&before, changes)?, before, path };
        place::remember(&note(), &edit)?;
        write(&edit.path, &edit.after)?;
        Ok(edit)
    }

    /// Puts the old text back, unless somebody has changed the file since.
    pub fn undo(&self) -> Result<()> {
        if fs::read_to_string(&self.path)? == self.after {
            write(&self.path, &self.before)?;
        }
        Self::keep()
    }

    /// The change is there to stay.
    pub fn keep() -> Result<()> {
        match fs::remove_file(note()) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// A change that was never finished, because the program or the computer stopped.
    pub fn left_over() -> Option<Self> {
        place::recall(&note())
    }
}

fn write(path: &std::path::Path, text: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path).map_or(0o644, |data| data.permissions().mode() & 0o777);
    // The file can be a link into another folder, and must stay one.
    util::write_atomic(&fs::canonicalize(path)?, text.as_bytes(), mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"{
  my.kernel = "latest"; # newest
  my.desktop.compositors = [ "mango" "hyprland" ];
  my.desktop.defaultSession = "mango";
  my.desktop.shell = "noctalia";
  my.features.apps.enable = true;
  my.features.apps.office.enable = false; # later = true;
  # my.features.old.enable = true;
  my.features.plymouth.theme = "spinner";
  my.features.agentbox.sshKeys = [ "ssh-ed25519 AAAA" ];
}
"#;

    fn text(text: &str) -> Value {
        Value::Text(text.into())
    }

    #[test]
    fn only_known_lines_count() {
        let (values, counts) = parse(FILE);
        assert_eq!(values.len(), 7);
        assert_eq!(values["apps.office"], Value::Switch(false));
        assert_eq!(values[COMPOSITORS], Value::List(vec!["mango".into(), "hyprland".into()]));
        assert_eq!((values[KERNEL].clone(), counts[SPLASH]), (text("latest"), 1));
    }

    #[test]
    fn everything_else_stays() {
        let changes = Values::from([
            (KERNEL.into(), text("zen")),
            (COMPOSITORS.into(), Value::List(vec!["hyprland".into()])),
            ("apps.office".into(), Value::Switch(true)),
            ("apps.media".into(), Value::Switch(false)),
        ]);
        let expected = FILE
            .replace("\"latest\"", "\"zen\"")
            .replace("[ \"mango\" \"hyprland\" ]", "[ \"hyprland\" ]")
            .replace(
                "office.enable = false; # later = true;",
                "office.enable = true; # later = true;\n  my.features.apps.media.enable = false;",
            );
        assert_eq!(render(FILE, &changes).unwrap(), expected);
    }

    #[test]
    fn strange_changes_are_refused() {
        let with = |key: &str, value: Value| render(FILE, &Values::from([(key.into(), value)])).is_err();
        assert!(with(KERNEL, text("a\"; evil = \"")));
        assert!(with("unknown", Value::Switch(true)));
        assert!(with("unknown.part", Value::Switch(true)));
        assert!(
            render(
                &FILE.replace("# my", "my").replace("old", "apps"),
                &Values::from([("apps".into(), Value::Switch(true))])
            )
            .is_err()
        );
    }

    #[test]
    fn choices_fit_together() {
        let mut values = parse(FILE).0;
        assert!(settle(&mut values).is_empty());
        values.insert(COMPOSITORS.into(), Value::List(vec!["niri".into()]));
        values.insert(SHELL.into(), text("caelestia"));
        assert_eq!(settle(&mut values).len(), 2);
        assert_eq!((values[SESSION].clone(), values[SHELL].clone()), (text("niri"), text("noctalia")));
    }
}
