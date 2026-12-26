//! Icons and screenshots of programs, from the search page of NixOS. Which program has which of them is one download for
//! a whole channel, so that the server does not learn from it what somebody has or looks for. The pictures themselves
//! follow one by one, when somebody can see them.

mod files;
mod server;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::place;
pub use files::{GROUP, fetch, read};

/// Changes with the format of the file.
const FORMAT: u32 = 1;
/// The channel that always has pictures.
const UNSTABLE: &str = "nixos-unstable";
/// Letters of a name and of the words below a picture, and pictures of one program. Nobody looks at more.
const LONGEST: (usize, usize) = (60, 240);
const MOST: usize = 24;

/// A picture on the server: its folder there and its name, which is a sum of what is in it. The name comes from the
/// internet and becomes a part of an address and of a path, so there is none that looks different.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct File(String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Svg,
    Png,
    Webp,
}

/// Where the server has them.
const FOLDERS: [&str; 2] = ["icons", "screenshots"];

impl File {
    fn new(folder: &str, name: &str) -> Option<Self> {
        let (sum, end) = name.split_once('.')?;
        let is_sum = sum.len() == 32 && sum.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        (FOLDERS.contains(&folder) && is_sum && kind(end).is_some()).then(|| Self(format!("{folder}/{name}")))
    }

    pub fn kind(&self) -> Kind {
        self.0.rsplit_once('.').and_then(|(_, end)| kind(end)).expect("no other name becomes a file")
    }
}

fn kind(end: &str) -> Option<Kind> {
    match end {
        "svg" => Some(Kind::Svg),
        "png" => Some(Kind::Png),
        "webp" => Some(Kind::Webp),
        _ => None,
    }
}

impl TryFrom<String> for File {
    type Error = &'static str;

    fn try_from(path: String) -> Result<Self, Self::Error> {
        path.split_once('/')
            .and_then(|(folder, name)| Self::new(folder, name))
            .ok_or("this is no name of a picture")
    }
}

impl From<File> for String {
    fn from(file: File) -> Self {
        file.0
    }
}

/// How a program looks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// What it calls itself, such as "GNU Image Manipulation Program". Empty if it does not say.
    pub title: String,
    pub icon: Option<File>,
    pub shots: Vec<Shot>,
}

/// A screenshot, with what is to be seen on it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shot {
    pub file: File,
    pub caption: String,
}

/// Everything that has a picture in one channel.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Pictures {
    format: u32,
    /// The revision of the list of packages that they were asked for.
    revision: String,
    /// The channel that they belong to. Not every one has its own.
    pub channel: String,
    looks: HashMap<String, Look>,
}

static LOADED: Mutex<Option<(String, Arc<Pictures>)>> = Mutex::new(None);

fn file(channel: &str) -> PathBuf {
    place::cache(&format!("pictures-{channel}.json"))
}

impl Pictures {
    /// What was downloaded last for this channel.
    pub fn recall(channel: &str) -> Option<Arc<Self>> {
        let mut loaded = LOADED.lock().ok()?;
        if let Some((name, pictures)) = &*loaded
            && name == channel
        {
            return Some(Arc::clone(pictures));
        }
        let pictures: Self = place::recall(&file(channel)).filter(|known: &Self| known.format == FORMAT)?;
        let pictures = Arc::new(pictures);
        *loaded = Some((channel.to_string(), Arc::clone(&pictures)));
        Some(pictures)
    }

    /// Whether they are as new as this list of packages.
    pub fn is_for(&self, revision: &str) -> bool {
        self.revision == revision
    }

    /// Gets them again for a newer list of packages.
    pub fn update(channel: &str, revision: &str) -> Result<()> {
        let (own, revision) = (home(channel), revision.to_string());
        let (other, looks) = match server::looks(&own)? {
            Some(looks) => (own, looks),
            // Very old and very new releases have none.
            None => (UNSTABLE.to_string(), server::looks(UNSTABLE)?.ok_or_else(|| server::no_answer(false))?),
        };
        let looks = looks.into_iter().collect();
        place::remember(&file(channel), &Self { format: FORMAT, revision, channel: other, looks })?;
        if let Ok(mut loaded) = LOADED.lock() {
            *loaded = None;
        }
        Ok(())
    }

    pub fn of(&self, attribute: &str) -> Option<&Look> {
        self.looks.get(attribute)
    }
}

/// The channel with the pictures for this one: the search page only knows releases and "unstable".
pub fn home(channel: &str) -> String {
    let is_release = |part: &&str| {
        let numbers = part.split_once('.');
        numbers.is_some_and(|(year, month)| [year, month].iter().all(|text| text.parse::<u8>().is_ok()))
    };
    let release = channel.split('-').find(is_release);
    release.map_or_else(|| UNSTABLE.into(), |release| format!("nixos-{release}"))
}

impl Look {
    /// What the server says about a package, if it has any picture.
    fn of(package: &Value) -> Option<Self> {
        let list = |key: &str| package[key].as_array().map_or(&[][..], Vec::as_slice);
        let name = package["package_pname"].as_str().unwrap_or_default();
        let entry = main(list("package_desktop_entries"), name);
        let icons = package["package_desktop_icons"].as_object();
        let icon = icons.and_then(|icons| {
            let named = entry.and_then(|entry| icons.get(entry["icon"].as_str()?));
            // The server has them in no order.
            let shortest = || icons.iter().min_by_key(|(name, _)| (name.len(), *name)).map(|(_, file)| file);
            File::new("icons", named.or_else(|| icons.get(name)).or_else(shortest)?.as_str()?)
        });
        let shot = |shot: &Value| {
            let file = File::new("screenshots", shot["largeFile"].as_str()?)?;
            Some(Shot { file, caption: plain(&shot["caption"], LONGEST.1) })
        };
        let look = Self {
            title: entry.map(|entry| plain(&entry["desktopName"], LONGEST.0)).unwrap_or_default(),
            icon,
            shots: list("package_screenshots").iter().filter_map(shot).take(MOST).collect(),
        };
        (look.icon.is_some() || !look.shots.is_empty()).then_some(look)
    }
}

/// The entry of a menu that stands for the whole package. A suite has one for each of its programs, and then there may be
/// none that does.
fn main<'a>(entries: &'a [Value], package: &str) -> Option<&'a Value> {
    let seen: Vec<&Value> = entries.iter().filter(|entry| entry["noDisplay"] != true).collect();
    let is_called = |key: &str| {
        let is = |entry: &&&Value| entry[key].as_str().is_some_and(|it| it.eq_ignore_ascii_case(package));
        seen.iter().find(is)
    };
    let only = || seen.first().filter(|_| seen.len() == 1);
    is_called("desktopName").or_else(|| is_called("icon")).or_else(only).copied()
}

/// One line of ordinary text.
fn plain(text: &Value, most: usize) -> String {
    let is_space = |letter: char| letter.is_whitespace() || letter.is_control();
    let words = text.as_str().unwrap_or_default().split(is_space).filter(|word| !word.is_empty());
    let text = words.collect::<Vec<_>>().join(" ");
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const SUM: &str = "f16e91ac7ad855e30e5bf7b14eb734ec";

    #[test]
    fn only_names_of_pictures_become_files() {
        let svg = File::new("icons", &format!("{SUM}.svg")).unwrap();
        assert_eq!((svg.kind(), &*svg.0), (Kind::Svg, &*format!("icons/{SUM}.svg")));
        for name in [
            "../../../.bashrc",
            "f16e.svg",
            SUM,
            &format!("{SUM}.exe"),
            &format!("{SUM}.svg/../x"),
            &format!("{SUM}.svg\n"),
            &format!("{SUM}.svg?x=y"),
            &format!("{}.svg", SUM.to_uppercase()),
            &format!("../{}.svg", &SUM[3..]),
        ] {
            assert_eq!(File::new("icons", name), None, "{name}");
        }
        assert_eq!(File::new("..", &format!("{SUM}.svg")), None);
        // Somebody may have changed what was written down.
        let read = |text: &str| serde_json::from_value::<File>(json!(text));
        assert!(read(&format!("screenshots/{SUM}.webp")).is_ok());
        assert!(read(&format!("icons/../{SUM}.svg")).is_err() && read("icons").is_err());
    }

    #[test]
    fn what_a_program_looks_like() {
        let look = Look::of(&json!({
            "package_pname": "kate",
            "package_desktop_entries": [
                { "desktopName": "KWrite", "icon": "kwrite", "noDisplay": false },
                { "desktopName": " Kate\n<b>editor</b>", "icon": "kate", "noDisplay": false }
            ],
            "package_desktop_icons": { "kwrite": format!("0{}.png", &SUM[1..]), "kate": format!("{SUM}.svg") },
            "package_screenshots": [
                { "file": "x.webp", "largeFile": format!("{SUM}.webp"), "caption": "Editing\u{7} code" },
                { "file": "y.webp", "largeFile": "../y.webp", "caption": "" }
            ]
        }));
        let look = look.unwrap();
        assert_eq!(look.title, "Kate <b>editor</b>");
        assert_eq!(look.icon, File::new("icons", &format!("{SUM}.svg")));
        assert_eq!(look.shots.len(), 1);
        assert_eq!(look.shots[0].caption, "Editing code");
        // Nothing to see, and things in another form than expected.
        for package in [json!({}), json!({ "package_desktop_entries": {}, "package_screenshots": 3 })] {
            assert_eq!(Look::of(&package), None);
        }
    }

    #[test]
    fn a_suite_is_not_one_of_its_programs() {
        let entry = |name: &str, icon: &str| json!({ "desktopName": name, "icon": icon });
        let suite =
            [entry("LibreOffice Base", "libreoffice-base"), entry("LibreOffice", "libreoffice-start")];
        assert_eq!(main(&suite, "libreoffice").unwrap()["icon"], "libreoffice-start");
        assert_eq!(main(&suite[..1], "libreoffice").unwrap()["icon"], "libreoffice-base");
        let hidden = json!({ "desktopName": "Handler", "noDisplay": true });
        assert_eq!(main(&[hidden], "handler"), None);
        assert_eq!(main(&[entry("One", "a"), entry("Two", "b")], "three"), None);
    }

    #[test]
    fn channels_with_pictures() {
        for (channel, wanted) in [
            ("nixos-unstable", "nixos-unstable"),
            ("nixpkgs-unstable", "nixos-unstable"),
            ("nixos-unstable-small", "nixos-unstable"),
            ("nixos-26.11", "nixos-26.11"),
            ("nixos-26.11-small", "nixos-26.11"),
            ("nixpkgs-26.05-darwin", "nixos-26.05"),
        ] {
            assert_eq!(home(channel), wanted);
        }
    }

    #[test]
    fn long_words_end() {
        assert_eq!(plain(&json!("a  b\tc"), 10), "a b c");
        assert_eq!(plain(&json!("ä".repeat(9)), 4), "ääää…");
        assert_eq!(plain(&Value::Null, 4), "");
    }
}
