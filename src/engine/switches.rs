//! What can be switched on this computer: everything that stands in the files with switches. This finds the files, adds
//! what NixOS knows about each option, and compares them with the running system. Which settings are switches, only the
//! person decides who writes the files.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use serde::Deserialize;

use super::{
    explain::Problem,
    generations,
    marked::{self, Texts},
    place::{self, Place},
    switchfile::{self, Setting},
};
pub use super::{
    marked::Proposal,
    switchfile::{MARK, Value, Values, parts},
};

/// What the module for NixOS writes down about the switches. It is a part of the system itself.
const KNOWN: &str = "etc/nix-manager/switches.json";
/// The file that is offered to somebody who has none.
const FIRST: &str = "switches.nix";

/// All switches of this computer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Switches {
    /// As they stand in the configuration. Those of this computer alone come last.
    pub files: Vec<File>,
    /// Every switch once, in the order of the files.
    pub list: Vec<Switch>,
    /// How to start, as long as there is no file, or nothing leads to it.
    pub start: Option<Proposal>,
    /// What each file said when the running system was built. One that the system does not know is missing.
    pub built: BTreeMap<String, Values>,
    /// Whether the running system comes with the module for NixOS, which writes that down.
    pub has_module: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct File {
    /// The place in the configuration, such as `hosts/desk/switches.nix`.
    pub name: String,
    /// Why it cannot be read. Its switches are missing then.
    pub problem: Option<Problem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Switch {
    /// The whole name of the option, such as `programs.steam.enable`.
    pub key: String,
    /// The file that it stands in.
    pub file: String,
    /// Empty for a line above all categories.
    pub category: String,
    /// What the file says.
    pub value: Value,
    /// What it does: the words of the person behind the line, else those of the option. Without an end.
    pub about: String,
    /// What else can stand there. Empty if nobody knows that, and for something that is only on or off.
    pub choices: Vec<String>,
}

/// The file that the module leaves in the system.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Known {
    /// By the place in the configuration.
    files: BTreeMap<String, Seen>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Seen {
    /// The file as it was when the system was built.
    text: String,
    options: BTreeMap<String, About>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct About {
    description: String,
    choices: Vec<String>,
}

impl Known {
    fn read() -> Option<Self> {
        place::recall(&Path::new(generations::RUNNING).join(KNOWN))
    }

    /// What is known about an option does not depend on the file. Somebody can have moved the line to another one.
    fn option(&self, key: &str) -> Option<&About> {
        self.files.values().find_map(|file| file.options.get(key))
    }
}

/// The files of this computer, and whether anything leads to each of them.
fn names(place: &Place, known: Option<&Known>) -> Vec<(String, bool)> {
    let was_built = |name: &str| known.is_some_and(|known| marked::of_system(&known.files, name).is_some());
    marked::find(place, MARK, was_built)
}

fn read(place: &Place, name: &str) -> Result<Vec<Setting>, Problem> {
    let text = marked::locate(place, name).and_then(|path| marked::read(name, &path))?;
    switchfile::read(name, &text)
}

impl Switches {
    pub fn find(place: &Place) -> Self {
        Self::from(place, Known::read().as_ref())
    }

    fn from(place: &Place, known: Option<&Known>) -> Self {
        let mut switches = Self { has_module: known.is_some(), ..Self::default() };
        let mut found = names(place, known);
        if !found.iter().any(|(_, is_used)| *is_used) {
            let made = found.pop().map(|(name, _)| name);
            switches.start = Some(Proposal {
                // Without the line at its top, a file with this name is something else.
                is_made: made.is_some(),
                ..Proposal::of(place, made, FIRST, first())
            });
            return switches;
        }
        for (name, _) in found.into_iter().filter(|(_, is_used)| *is_used) {
            let (settings, problem) = match read(place, &name) {
                Ok(settings) => (settings, None),
                Err(problem) => (Vec::new(), Some(problem)),
            };
            for setting in settings {
                if switches.get(&setting.key).is_none() {
                    switches.list.push(Switch::of(&name, setting, known));
                }
            }
            if let Some(seen) = known.and_then(|known| marked::of_system(&known.files, &name)) {
                let before = switchfile::read(&name, &seen.text).unwrap_or_default();
                let before = before.into_iter().map(|setting| (setting.key, setting.value));
                switches.built.insert(name.clone(), before.collect());
            }
            switches.files.push(File { name, problem });
        }
        switches
    }

    pub fn get(&self, key: &str) -> Option<&Switch> {
        self.list.iter().find(|one| one.key == key)
    }

    /// What the files say.
    pub fn values(&self) -> Values {
        self.list.iter().map(|one| (one.key.clone(), one.value.clone())).collect()
    }

    /// Whether the running system was built with something else. Without an answer, it is not.
    pub fn is_waiting(&self, key: &str, value: &Value) -> bool {
        let built = self.get(key).and_then(|one| self.built.get(&one.file));
        built.is_some_and(|built| built.get(key) != Some(value))
    }

    /// Those that the files have and the running system does not have yet.
    pub fn pending(&self) -> impl Iterator<Item = &String> {
        self.list.iter().filter(|one| self.is_waiting(&one.key, &one.value)).map(|one| &one.key)
    }

    /// Whether this is all that can be switched. Without a configuration, or with a file that nobody can read, something
    /// can be missing.
    pub fn is_complete(&self) -> bool {
        self.start.is_some() || !self.files.is_empty() && self.files.iter().all(|file| file.problem.is_none())
    }

    /// Whether there is a file that the running system knows nothing about, but would after the next build.
    pub fn is_new(&self) -> bool {
        self.has_module && self.files.iter().any(|file| !self.built.contains_key(&file.name))
    }

    /// The list that one of a few has to be from, such as all desktops for the one that starts. Both stand below the same
    /// name and have the same choices.
    pub fn list_for(&self, key: &str) -> Option<&Switch> {
        let names = |one: &Switch| one.choices.iter().cloned().collect::<BTreeSet<String>>();
        let one =
            self.get(key).filter(|one| matches!(one.value, Value::Text(_)) && !one.choices.is_empty())?;
        self.list.iter().find(|all| {
            let above = all.key.rfind('.').map(|dot| &all.key[..=dot]);
            matches!(all.value, Value::List(_))
                && above.is_some_and(|above| one.key.starts_with(above))
                && names(all) == names(one)
        })
    }

    /// Takes the first one of such a list where the chosen one is not in it any more. Says which have changed.
    pub fn settle(&self, values: &mut Values) -> Vec<String> {
        let mut changed = Vec::new();
        for one in &self.list {
            let list = self.list_for(&one.key).and_then(|all| values.get(&all.key));
            let (Some(Value::List(list)), Some(Value::Text(text))) = (list, values.get(&one.key)) else {
                continue;
            };
            if let Some(first) = list.first().filter(|_| !list.contains(text)).cloned() {
                values.insert(one.key.clone(), Value::Text(first));
                changed.push(one.key.clone());
            }
        }
        changed
    }
}

impl Switch {
    fn of(file: &str, setting: Setting, known: Option<&Known>) -> Self {
        let Setting { key, value, category, remark } = setting;
        let option = known.and_then(|known| known.option(&key));
        let about = if remark.is_empty() {
            option.map(|option| about(&option.description)).unwrap_or_default()
        } else {
            remark.trim_end_matches('.').into()
        };
        let choices = match value {
            Value::Switch(_) => Vec::new(),
            _ => option.map(|option| option.choices.clone()).unwrap_or_default(),
        };
        Self { key, file: file.into(), category, value, about, choices }
    }
}

/// The first sentence of a description, without the signs that only belong to its form.
fn about(description: &str) -> String {
    let first = description.trim().split("\n\n").next().unwrap_or_default();
    let words = first.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut text = String::new();
    let mut rest = words.as_str();
    while let Some(at) = rest.find(['`', '{', '[', ']']) {
        let (before, sign) = rest.split_at(at);
        text += before;
        // "{option}`a.b`" names a kind, and "[words](address)" leads somewhere.
        let skipped = match &sign[..1] {
            "{" => sign.find('}').filter(|end| sign[end + 1..].starts_with('`')).map(|end| end + 1),
            "]" if sign.starts_with("](") => sign.find(')').map(|end| end + 1),
            "`" | "[" => Some(1),
            _ => None,
        };
        text += if skipped.is_none() { &sign[..1] } else { "" };
        rest = &sign[skipped.unwrap_or(1)..];
    }
    text += rest;
    let begins = |at: usize| text[at + 2..].starts_with(char::is_uppercase);
    let end = text.match_indices(". ").map(|(at, _)| at).find(|at| begins(*at)).unwrap_or(text.len());
    let text = text[..end].trim_end_matches('.');
    let shorter = text.strip_prefix("Whether to enable ").or(text.strip_prefix("Whether to "));
    shorter.unwrap_or(text).into()
}

/// How a file with switches begins, with one of them as an example.
fn first() -> String {
    format!("{MARK}\n{{ ... }}:\n{{\n  # Gaming\n  programs.gamemode.enable = false;\n}}\n")
}

/// Works out the files with other values, but does not write them yet.
pub fn change(place: &Place, changes: &Values, texts: &mut Texts) -> Result<(), Problem> {
    if changes.is_empty() {
        return Ok(());
    }
    let mut files: Vec<(String, Vec<Setting>)> = Vec::new();
    // One that nothing leads to is not a part of this system.
    for (name, _) in names(place, Known::read().as_ref()).into_iter().filter(|(_, is_used)| *is_used) {
        let settings = read(place, &name)?;
        files.push((name, settings));
    }
    for (key, value) in changes {
        let has_it = |(_, settings): &&(String, Vec<Setting>)| settings.iter().any(|one| one.key == *key);
        let own: Vec<&str> = files.iter().filter(has_it).map(|(name, _)| name.as_str()).collect();
        let name = match own[..] {
            [] => {
                let advice = "Somebody has changed the configuration in the meantime.";
                return Err(Problem::new(format!("{key} is in no file with switches"), advice));
            }
            [name] => name,
            [one, other, ..] => return Err(switchfile::set_twice(key, &[one, other])),
        };
        let text = texts.of(place, name)?;
        *text = switchfile::change(name, text, key, value)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::util::Scratch;

    const SHARED: &str = "{ ... }:\n{\n  # Desktop\n  my.desktops = [ \"niri\" \"sway\" ];\n  my.login.first = \"sway\";\n  my.kernel = \"zen\"; # Needs a restart.\n}\n";
    const OWN: &str = "{\n  # Gaming\n  programs.steam.enable = true;\n  my.kernel = \"lts\";\n}\n";

    fn text(text: &str) -> Value {
        Value::Text(text.into())
    }

    fn texts(texts: &str) -> Value {
        Value::List(texts.split_whitespace().map(str::to_string).collect())
    }

    /// A configuration with a file for all computers and one for this computer.
    fn folder(name: &str) -> (Scratch, Place) {
        let scratch = Scratch::new(&format!("switches-{name}"));
        let place = Place { folder: scratch.0.clone(), host: "desk".into() };
        fs::create_dir_all(place.folder.join("hosts/desk")).unwrap();
        fs::write(place.folder.join("flake.nix"), "{ a = ./shared.nix; b = ./hosts/desk; }").unwrap();
        fs::write(place.folder.join("shared.nix"), format!("{MARK}\n{SHARED}")).unwrap();
        fs::write(place.folder.join("hosts/desk/default.nix"), format!("{MARK}\n{OWN}")).unwrap();
        (scratch, place)
    }

    fn known() -> Known {
        let about = |description: &str, choices: &str| About {
            description: description.into(),
            choices: choices.split_whitespace().map(str::to_string).collect(),
        };
        let options = [
            ("my.desktops", about("What the login screen offers.", "sway niri mango")),
            ("my.login.first", about("", "niri mango sway")),
            ("my.kernel", about("The core of the system.", "lts zen")),
            ("programs.steam.enable", about("Whether to enable Steam.", "")),
        ];
        let options = options.into_iter().map(|(key, about)| (key.to_string(), about)).collect();
        let seen = Seen { text: SHARED.replace("zen", "lts"), options };
        Known { files: BTreeMap::from([("nested/shared.nix".to_string(), seen)]) }
    }

    #[test]
    fn what_the_files_and_the_system_say() {
        let (_folder, place) = folder("say");
        let switches = Switches::from(&place, Some(&known()));
        let files: Vec<&str> = switches.files.iter().map(|file| &file.name[..]).collect();
        assert_eq!(files, ["shared.nix", "hosts/desk/default.nix"]);
        let seen: Vec<_> = switches.list.iter().map(|one| (&one.key[..], &one.about[..])).collect();
        let wanted = [
            ("my.desktops", "What the login screen offers"),
            ("my.login.first", ""),
            // The person who has written the file knows better.
            ("my.kernel", "Needs a restart"),
            ("programs.steam.enable", "Steam"),
        ];
        assert_eq!(seen, wanted);
        // The system has never seen the other file, so nobody knows what it was built with.
        assert_eq!(switches.pending().collect::<Vec<_>>(), ["my.kernel"]);
        assert!(!switches.is_waiting("my.kernel", &text("lts")) && switches.is_new());
        assert!(!switches.is_waiting("programs.steam.enable", &Value::Switch(false)));

        // Without the module, the files have to do.
        let switches = Switches::from(&place, None);
        assert_eq!((switches.list.len(), switches.pending().count(), switches.is_new()), (4, 0, false));
        assert!(switches.list.iter().all(|one| one.choices.is_empty()));

        // One that cannot be read is no reason to leave out the other one.
        fs::write(place.folder.join("shared.nix"), format!("{MARK}\n{{ a = ; }}")).unwrap();
        let switches = Switches::from(&place, None);
        assert_eq!(switches.files[0].problem.as_ref().unwrap().title, "shared.nix has a mistake");
        assert!(!switches.is_complete() && !Switches::default().is_complete());
        assert_eq!(switches.list.len(), 2);
    }

    #[test]
    fn a_first_file() {
        let (_folder, place) = folder("first");
        for name in ["shared.nix", "hosts/desk/default.nix"] {
            fs::write(place.folder.join(name), "{ }").unwrap();
        }
        let start = || Switches::from(&place, None).start.unwrap();
        assert_eq!((&start().name[..], start().is_made), ("hosts/desk/switches.nix", false));
        let read = switchfile::read("", &start().text).unwrap();
        assert_eq!((&read[0].key[..], &read[0].category[..]), ("programs.gamemode.enable", "Gaming"));
        fs::write(start().file, "{ }").unwrap();
        assert!(!start().is_made);
        fs::write(start().file, start().text).unwrap();
        assert!(start().is_made);
        // It counts as soon as something leads to it.
        fs::write(place.folder.join("shared.nix"), "{ imports = [ ./hosts/desk/switches.nix ]; }").unwrap();
        assert_eq!(Switches::from(&place, None).list.len(), 1);
    }

    #[test]
    fn choices_fit_together() {
        let (_folder, place) = folder("fit");
        let switches = Switches::from(&place, Some(&known()));
        let mut values = switches.values();
        assert!(switches.settle(&mut values).is_empty());
        values.insert("my.desktops".into(), texts("mango niri"));
        assert_eq!(switches.settle(&mut values), ["my.login.first"]);
        assert_eq!((&values["my.login.first"], &values["my.kernel"]), (&text("mango"), &text("zen")));
        values.insert("my.desktops".into(), texts(""));
        assert!(switches.settle(&mut values).is_empty());
    }

    #[test]
    fn changes_in_several_files() {
        let (_folder, place) = folder("several");
        let plan = |changes: &[(&str, Value)]| {
            let changes = changes.iter().map(|(key, value)| (key.to_string(), value.clone())).collect();
            let mut texts = Texts::default();
            change(&place, &changes, &mut texts).map_err(|problem| problem.title)?;
            Ok::<_, String>(texts.files())
        };
        let files =
            plan(&[("my.desktops", texts("sway")), ("programs.steam.enable", Value::Switch(false))]).unwrap();
        assert_eq!(files.len(), 2);
        assert!(
            files.iter().all(|file| file.before.matches('\n').count() == file.after.matches('\n').count())
        );
        // Nothing is written before all of it is known to work.
        assert_eq!(fs::read_to_string(&files[1].path).unwrap(), files[1].before);
        let twice = plan(&[("my.kernel", text("lts"))]).unwrap_err();
        assert_eq!(twice, "my.kernel is set in shared.nix and in hosts/desk/default.nix");
        assert_eq!(plan(&[("my.old", text("a"))]).unwrap_err(), "my.old is in no file with switches");
    }

    #[test]
    fn descriptions_become_words() {
        for (description, words) in [
            ("Whether to enable the X server.", "the X server"),
            ("Whether to install fish. More.", "install fish"),
            (
                "Runs {command}`foo`, e.g. at\nnight. See [the manual](https://a.b/c).",
                "Runs foo, e.g. at night",
            ),
            ("Use {or} not {option}`a.b`.\n\nMore about it.", "Use {or} not a.b"),
            ("", ""),
        ] {
            assert_eq!(about(description), words);
        }
    }
}
