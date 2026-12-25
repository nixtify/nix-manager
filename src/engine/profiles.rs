//! Programs that a user installed on their own with `nix profile`, next to those of the system.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use anyhow::{Context, Result};
use serde::Deserialize;

use super::{
    check::{Check, State},
    generations,
    index::{self, Found, Index},
    known,
    listfile::plain_name,
    live::Live,
    lock::{self, Origin},
    nixlog::{self, Reader},
    run, store,
};
use crate::{paths, util::Cancel};

pub const STEPS: [(&str, &str); 2] = [("Look up", "search"), ("Download and build", "download")];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub name: String,
    /// What it is in its source, such as `legacyPackages.x86_64-linux.hello`.
    pub attribute: String,
    pub version: String,
    pub origin: Origin,
    pub source: String,
    pub revision: String,
    pub paths: Vec<String>,
}

impl Entry {
    /// The part of the attribute that people type.
    pub fn short(&self) -> &str {
        let mut parts = self.attribute.splitn(3, '.');
        match (parts.next(), parts.next(), parts.next()) {
            (Some("legacyPackages" | "packages"), Some(_), Some(rest)) => rest,
            _ => &self.attribute,
        }
    }

    /// The list of packages that tells about it, if there is one.
    pub fn channel(&self) -> Option<&str> {
        self.origin.branch().filter(|branch| self.origin.is_nixpkgs() && index::is_channel(branch))
    }
}

/// One of the states a profile was in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Version {
    pub number: u32,
    pub created: i64,
    pub is_current: bool,
    /// What was different to the one before, such as "Added mpv".
    pub changes: Vec<String>,
}

#[derive(Default, Deserialize)]
struct Manifest {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    elements: Elements,
}

/// Older versions of Nix wrote a list without names.
#[derive(Deserialize)]
#[serde(untagged)]
enum Elements {
    Named(BTreeMap<String, Element>),
    Plain(Vec<Element>),
}

impl Default for Elements {
    fn default() -> Self {
        Self::Plain(Vec::new())
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Element {
    attr_path: Option<String>,
    original_url: Option<String>,
    url: Option<String>,
    store_paths: Vec<String>,
}

/// The link that stands for the profile of this user.
pub(super) fn link() -> PathBuf {
    let usual = paths::state_home().join("nix/profiles/profile");
    let short = paths::home().join(".nix-profile");
    match fs::read_link(&short) {
        Ok(target) if target.is_absolute() => target,
        _ if usual.is_symlink() => usual,
        _ => short,
    }
}

fn read_manifest(profile: &Path) -> Option<Vec<Entry>> {
    let manifest: Manifest = serde_json::from_slice(&fs::read(profile.join("manifest.json")).ok()?).ok()?;
    let elements: Vec<(String, Element)> = match manifest.elements {
        Elements::Named(elements) => elements.into_iter().collect(),
        Elements::Plain(elements) => {
            // Version 1 and 2 have no names, and Nix makes them up from the attribute.
            let _ = manifest.version;
            elements
                .into_iter()
                .map(|element| {
                    let name = element.attr_path.as_deref().and_then(|path| path.rsplit('.').next());
                    let from_path = || element.store_paths.first().map(|path| store::split_name(path).0);
                    (name.or_else(from_path).unwrap_or("unknown").to_string(), element)
                })
                .collect()
        }
    };
    let entry = |(name, element): (String, Element)| {
        let source = element.original_url.unwrap_or_default();
        let revision = revision_in(element.url.as_deref().unwrap_or_default());
        Entry {
            version: element
                .store_paths
                .iter()
                .map(|path| store::split_name(path).1)
                .find(|version| !version.is_empty())
                .unwrap_or_default()
                .into(),
            attribute: element.attr_path.unwrap_or_default(),
            origin: Origin::from_url(&source),
            paths: element.store_paths,
            name,
            source,
            revision,
        }
    };
    Some(elements.into_iter().map(entry).collect())
}

/// What is installed. Only reads one file.
pub fn read() -> Vec<Entry> {
    read_manifest(&link()).unwrap_or_default()
}

/// The states this profile was in, newest first.
pub fn history() -> Vec<Version> {
    let link = link();
    let (Some(folder), Some(name)) = (link.parent(), link.file_name()) else { return Vec::new() };
    let current = store::target(&link);
    let links = generations::links(folder, &name.to_string_lossy());
    let states: Vec<BTreeMap<String, String>> = links
        .iter()
        .take(31)
        .map(|(_, _, link)| {
            let entries = read_manifest(link).unwrap_or_default();
            entries.into_iter().map(|entry| (entry.name, entry.version)).collect()
        })
        .collect();
    let empty = BTreeMap::new();
    links
        .iter()
        .take(30)
        .enumerate()
        .map(|(at, (number, created, link))| Version {
            number: *number,
            created: *created,
            is_current: store::target(link) == current,
            changes: differences(states.get(at + 1).unwrap_or(&empty), &states[at]),
        })
        .collect()
}

/// GitHub's address has the whole revision in it, that of a channel only the start:
/// ".../nixos-27.05pre1143916.23bf3288d87f/nixexprs.tar.xz"
fn revision_in(url: &str) -> String {
    let address = url.split_once('?').map_or(url, |(address, _)| address);
    let is_start = |part: &&str| part.len() >= 11 && part.bytes().all(|byte| byte.is_ascii_hexdigit());
    url.split(['/', '?', '&', '=', '#'])
        .find(|part| lock::is_revision(part))
        .or_else(|| address.split(['/', '.']).rfind(is_start))
        .unwrap_or_default()
        .to_string()
}

fn differences(before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) -> Vec<String> {
    let mut found = Vec::new();
    for (name, version) in after {
        match before.get(name) {
            // The first state of all has nothing before it, so everything would be new.
            None if before.is_empty() && after.len() > 1 => {
                return vec![format!("Started with {} programs", after.len())];
            }
            None => found.push(format!("Added {name}")),
            Some(old) if old != version => found.push(format!("{name} {old} → {version}")),
            _ => {}
        }
    }
    found.extend(
        before.keys().filter(|name| !after.contains_key(*name)).map(|name| format!("Removed {name}")),
    );
    found
}

/// Which programs have something new, each with the version that comes, if that is known.
pub fn news(entries: &[Entry], check: &Check) -> BTreeMap<String, Option<String>> {
    let is_new = |entry: &&Entry| matches!(check.state(&entry.origin, &entry.revision), State::New(_));
    let entries: Vec<&Entry> = entries.iter().filter(is_new).collect();
    let names: HashSet<String> = entries.iter().filter_map(|entry| plain_name(entry.short())).collect();
    let mut lists: HashMap<&str, HashMap<String, Found>> = HashMap::new();
    for channel in entries.iter().filter_map(|entry| entry.channel()) {
        let pick = || Index::recall(channel).map(|index| index.pick(&names)).unwrap_or_default();
        lists.entry(channel).or_insert_with(pick);
    }
    let news = |entry: &&Entry| {
        let found = entry.channel().and_then(|channel| lists[channel].get(&plain_name(entry.short())?));
        let version = found.map(|found| found.entry().version).filter(|version| !version.is_empty());
        // The source has moved on, but not this program. A version with a suffix is a part of the same one.
        let is_same = version.is_some_and(|version| {
            entry.version == version || entry.version.starts_with(&format!("{version}-"))
        });
        (!is_same).then(|| (entry.name.clone(), version.map(str::to_string)))
    };
    entries.iter().filter_map(news).collect()
}

fn change(mut command: Command, live: &Live, cancel: &Cancel) -> Result<()> {
    command.arg("--profile").arg(link_or_new()?);
    let mut reader = Reader::new(live);
    nixlog::follow(command, cancel, &mut reader).map(drop)
}

/// Nix makes the profile when it is needed first, but not the folder around it.
fn link_or_new() -> Result<PathBuf> {
    let link = link();
    let link = if link.is_symlink() || link.ends_with("profile") {
        link
    } else {
        paths::state_home().join("nix/profiles/profile")
    };
    fs::create_dir_all(link.parent().context("The profile has no folder")?)?;
    Ok(link)
}

/// Installs a package. `source` is a flake, such as `github:NixOS/nixpkgs/nixos-unstable`.
pub fn add(source: &str, attribute: &str, allows_unfree: bool, live: &Live, cancel: &Cancel) -> Result<()> {
    live.step("Look up", format!("Looking up {attribute}"));
    let mut command = run::nix(&["profile", word_for_adding()]);
    if allows_unfree {
        command.env("NIXPKGS_ALLOW_UNFREE", "1").arg("--impure");
    }
    let quoted: Vec<String> = attribute.split('.').map(quote).collect();
    command.arg(format!("{source}#{}", quoted.join(".")));
    step_when_loading(live);
    change(command, live, cancel)
}

/// Nix has a new name for it since 2.30, and Lix does not know that one.
fn word_for_adding() -> &'static str {
    let version = run::read_within(run::nix(&["--version"]), Duration::from_secs(5)).unwrap_or_default();
    if knows_add(&version) { "add" } else { "install" }
}

/// "nix (Nix) 2.34.6", "nix (Lix, like Nix) 2.95.4"
fn knows_add(version: &str) -> bool {
    let first = version.lines().next().unwrap_or_default();
    let mut numbers = first.rsplit(' ').next().unwrap_or_default().split('.').map(str::parse::<u32>);
    let (large, small) = (numbers.next().and_then(Result::ok), numbers.next().and_then(Result::ok));
    // Without any answer it is most likely a new one.
    !first.contains("Lix") && large.zip(small).is_none_or(|version| version >= (2, 30))
}

/// Names such as `7zz` must be quoted.
fn quote(name: &str) -> String {
    let is_plain = name.starts_with(|letter: char| letter.is_ascii_alphabetic() || letter == '_')
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_-'".contains(&byte));
    if is_plain { name.into() } else { format!("\"{name}\"") }
}

pub fn remove(name: &str, live: &Live, cancel: &Cancel) -> Result<()> {
    live.step("Look up", format!("Removing {name}"));
    change(run::nix(&["profile", "remove", name]), live, cancel)
}

/// Brings programs to their newest version. The answer names those that are different now.
pub fn upgrade(names: &[String], live: &Live, cancel: &Cancel) -> Result<Vec<String>> {
    live.step("Look up", "Asking for new versions");
    let before = read();
    // They were allowed when they were installed, and Nix has forgotten that.
    let allows_unfree = before.iter().filter(|entry| names.contains(&entry.name)).any(may_be_unfree);
    let mut command = run::nix(&["profile", "upgrade", "--refresh", "--no-write-lock-file"]);
    if allows_unfree {
        command.env("NIXPKGS_ALLOW_UNFREE", "1").arg("--impure");
    }
    command.args(names);
    step_when_loading(live);
    change(command, live, cancel)?;
    Ok(updated(&before, &read()))
}

/// Whether a program needs a word to be updated, because it is not free or because nobody knows that.
fn may_be_unfree(entry: &Entry) -> bool {
    let channel = entry.origin.branch().filter(|branch| index::is_channel(branch));
    let index = channel.and_then(Index::recall);
    let is_free = index.as_ref().and_then(|index| index.get(entry.short())).map(|one| one.is_free);
    entry.origin.is_nixpkgs() && is_free != Some(true)
}

fn updated(before: &[Entry], after: &[Entry]) -> Vec<String> {
    let is_new = |entry: &&Entry| before.iter().any(|old| old.name == entry.name && old.paths != entry.paths);
    after.iter().filter(is_new).map(|entry| entry.name.clone()).collect()
}

/// "2 programs are new, nothing newer for mpv"
pub fn outcome(wanted: &[String], updated: &[String]) -> String {
    let same: Vec<String> = wanted.iter().filter(|name| !updated.contains(name)).cloned().collect();
    let new = match updated {
        [] => return format!("There is nothing newer for {}", known::names(&same)),
        [one] => format!("{one} is updated"),
        _ => format!("{} programs are updated", updated.len()),
    };
    if same.is_empty() { new } else { format!("{new}. There is nothing newer for {}", known::names(&same)) }
}

/// Goes back to an earlier state of the profile.
pub fn go_back(number: u32, live: &Live, cancel: &Cancel) -> Result<()> {
    live.step("Look up", format!("Going back to version {number}"));
    change(run::nix(&["profile", "rollback", "--to", &number.to_string()]), live, cancel)
}

/// The second step begins with the first tile. Nix does not say when it is done with looking up.
fn step_when_loading(live: &Live) {
    let live = live.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_millis(60));
            let (has_items, is_over) = {
                let state = live.lock();
                (!state.items.is_empty(), state.active_step().is_none_or(|step| step.name != "Look up"))
            };
            if is_over {
                return;
            }
            if has_items {
                live.step("Download and build", "Downloading");
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_an_update_brought() {
        let entry = |name: &str, path: &str| Entry {
            name: name.into(),
            paths: vec![path.into()],
            ..Entry::default()
        };
        let before = [entry("mpv", "1"), entry("vlc", "1"), entry("sox", "1")];
        let after = [entry("mpv", "2"), entry("vlc", "1"), entry("sox", "2")];
        let names = |list: &[&str]| -> Vec<String> { list.iter().map(|name| name.to_string()).collect() };
        let new = updated(&before, &after);
        assert_eq!(new, ["mpv", "sox"]);
        assert_eq!(outcome(&names(&["mpv", "sox"]), &new), "2 programs are updated");
        assert_eq!(outcome(&names(&["mpv"]), &names(&["mpv"])), "mpv is updated");
        assert_eq!(outcome(&names(&["vlc"]), &[]), "There is nothing newer for vlc");
        let some = outcome(&names(&["mpv", "vlc", "sox"]), &new);
        assert_eq!(some, "2 programs are updated. There is nothing newer for vlc");
    }

    #[test]
    fn older_versions_have_another_word() {
        for (version, knows) in [
            ("nix (Nix) 2.34.6", true),
            ("nix (Nix) 2.28.5\n", false),
            ("nix (Nix) 3.0pre", true),
            ("nix (Lix, like Nix) 2.95.4\nSystem type: x86_64-linux", false),
            ("", true),
        ] {
            assert_eq!(knows_add(version), knows, "{version}");
        }
    }

    #[test]
    fn a_profile_and_its_past() {
        let folder = std::env::temp_dir().join(format!("nix-manager-profile-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let revision = "2".repeat(40);
        let text = format!(
            r#"{{"elements":{{"hello":{{"attrPath":"legacyPackages.x86_64-linux.hello","originalUrl":"github:NixOS/nixpkgs/nixos-unstable","storePaths":["/nix/store/s8pga4pj15p7yhx2ksgcy12rif9xqbrc-hello-2.12.3"],"url":"github:NixOS/nixpkgs/{revision}?narHash=sha256-x%3D"}}}},"version":3}}"#
        );
        fs::write(folder.join("manifest.json"), text).unwrap();
        let entries = read_manifest(&folder).unwrap();
        assert_eq!((entries[0].name.as_str(), entries[0].version.as_str()), ("hello", "2.12.3"));
        assert_eq!((entries[0].short(), entries[0].revision.as_str()), ("hello", revision.as_str()));
        assert!(entries[0].origin.is_nixpkgs());

        let old = r#"{"elements":[{"attrPath":"packages.x86_64-linux.tool","storePaths":[]}],"version":2}"#;
        fs::write(folder.join("manifest.json"), old).unwrap();
        assert_eq!(read_manifest(&folder).unwrap()[0].name, "tool");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn news_of_programs() {
        let entry = |name: &str, path: &str| Entry {
            name: name.into(),
            paths: vec![path.into()],
            origin: Origin::from_url("github:a/b"),
            revision: "old".into(),
            ..Entry::default()
        };
        let newest = [("https://github.com/a/b HEAD".to_string(), "new".to_string())].into();
        let check = Check { newest, ..Check::default() };
        // One that is locked to a revision has nothing to wait for.
        let locked =
            Entry { origin: Origin::from_url(&format!("github:a/b/{}", "1".repeat(40))), ..entry("c", "1") };
        let current = Entry { revision: "new".into(), ..entry("d", "1") };
        let news = news(&[entry("a", "1"), locked, current], &check);
        assert_eq!(news, BTreeMap::from([("a".to_string(), None)]));
    }

    #[test]
    fn what_changed() {
        let state =
            |list: &[(&str, &str)]| list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let (old, new) = (state(&[("a", "1"), ("b", "1")]), state(&[("a", "2"), ("c", "1")]));
        assert_eq!(
            revision_in(
                "https://releases.nixos.org/nixos/unstable/nixos-27.05pre1143916.23bf3288d87f/nixexprs.tar.xz?x=1"
            ),
            "23bf3288d87f"
        );
        assert_eq!(revision_in("https://example.org/a.tar.gz"), "");
        assert_eq!(differences(&old, &new), ["a 1 → 2", "Added c", "Removed b"]);
        assert_eq!((quote("7zz"), quote("mpv")), ("\"7zz\"".into(), "mpv".into()));
    }
}
