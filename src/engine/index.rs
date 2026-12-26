//! The list of all packages in a channel. NixOS publishes it with every update. It answers two questions at once:
//! which versions an update brings, before anything is worked out, and which packages there are to install.

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    fmt::{self, Write},
    fs,
    io::{BufReader, Read},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, bail};
use serde::{
    Deserialize, Deserializer,
    de::{DeserializeSeed, IgnoredAny, MapAccess, Visitor},
};
use serde_json::Value;

use super::{
    details,
    listfile::plain_name,
    modules, place, run,
    store::{Change, Changes, Kind, Packages},
};
use crate::util;

/// Changes with the format of the file below.
const FORMAT: &str = "nix-manager packages 1";

#[derive(Clone, Debug, PartialEq)]
pub struct Entry<'a> {
    /// What Nix calls it, such as `kdePackages.kate`.
    pub attribute: &'a str,
    pub name: &'a str,
    pub version: &'a str,
    pub is_free: bool,
    /// Marked as broken or as having known holes, so that Nix refuses it.
    pub is_blocked: bool,
    pub page: &'a str,
    pub description: &'a str,
}

/// One line for each package. All of it stays one piece of text, because that is small and quick to search.
pub struct Index {
    pub revision: String,
    text: String,
}

/// One package of an index, for somebody who keeps it. It holds on to the whole list, which is there anyway.
#[derive(Clone)]
pub struct Found {
    index: Arc<Index>,
    /// Where its line starts.
    start: usize,
}

impl Found {
    fn new(index: &Arc<Index>, entry: &Entry) -> Self {
        let start = entry.attribute.as_ptr() as usize - index.text.as_ptr() as usize;
        Self { index: Arc::clone(index), start }
    }

    pub fn entry(&self) -> Entry<'_> {
        let line = self.index.text[self.start..].lines().next();
        line.and_then(entry).expect("it was read from this line before")
    }

    /// The revision of Nixpkgs that the list was made from.
    pub fn revision(&self) -> &str {
        &self.index.revision
    }
}

impl PartialEq for Found {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.index, &other.index) && self.start == other.start
    }
}

static LOADED: Mutex<Option<(String, Arc<Index>)>> = Mutex::new(None);

fn file(channel: &str) -> PathBuf {
    place::cache(&format!("packages-{channel}.tsv"))
}

/// Whether NixOS publishes a list for this branch of Nixpkgs.
pub fn is_channel(branch: &str) -> bool {
    (branch.starts_with("nixos-") || branch.starts_with("nixpkgs-"))
        && branch.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-.".contains(&byte))
}

impl Index {
    /// The list as it was downloaded last, if there is one.
    pub fn recall(channel: &str) -> Option<Arc<Self>> {
        let mut loaded = LOADED.lock().ok()?;
        if let Some((name, index)) = &*loaded
            && name == channel
        {
            return Some(Arc::clone(index));
        }
        let index = Arc::new(Self::parse(fs::read_to_string(file(channel)).ok()?)?);
        *loaded = Some((channel.to_string(), Arc::clone(&index)));
        Some(index)
    }

    pub fn parse(text: String) -> Option<Self> {
        let (format, revision) = text.lines().next()?.split_once('\t')?;
        let (is_known, revision) = (format == FORMAT, revision.to_string());
        is_known.then_some(Self { revision, text })
    }

    /// Gets the current list, unless it is the one that is here already.
    pub fn update(channel: &str) -> Result<Arc<Self>> {
        if !is_channel(channel) {
            bail!("There is no list of packages for {channel}");
        }
        let start = format!("https://channels.nixos.org/{channel}");
        let revision = run::read(curl(&format!("{start}/git-revision"), 15))
            .context("Cannot reach channels.nixos.org")?
            .trim()
            .to_string();
        if let Some(index) = Self::recall(channel)
            && index.revision == revision
            && details::has(channel, &revision)
        {
            return Ok(index);
        }
        // Only the NixOS channels have this list, and everything else works without it.
        let modules = download(&format!("{start}/options.json.br"), 60, |options| modules::read(options));
        let mut tables = Tables::new(&revision, modules.unwrap_or_default());
        download(&format!("{start}/packages.json.br"), 180, |packages| {
            let read =
                Document(&mut tables).deserialize(&mut serde_json::Deserializer::from_reader(packages));
            read.context("The list of packages looks different than expected")
        })?;
        // The details come first, so that they are there whenever the index is.
        tables.details.save(channel)?;
        util::write_atomic(&file(channel), tables.index.as_bytes(), 0o600)?;
        if let Ok(mut loaded) = LOADED.lock() {
            *loaded = None;
        }
        Self::recall(channel).context("The list of packages is empty")
    }

    fn entries(&self) -> impl Iterator<Item = Entry<'_>> {
        self.text.lines().skip(1).filter_map(entry)
    }

    /// How many packages there are.
    pub fn count(&self) -> usize {
        self.text.lines().skip(1).count()
    }

    /// The packages with these names, as they stand in a list of programs. All of them at once, because that takes as long
    /// as looking for a single one.
    pub fn pick(self: &Arc<Self>, names: &HashSet<String>) -> HashMap<String, Found> {
        let named = |entry: Entry| {
            // Only a few attributes have quotes.
            let plain = entry.attribute.contains('"').then(|| plain_name(entry.attribute)).flatten();
            let name = plain.as_deref().unwrap_or(entry.attribute);
            names.get(name).map(|name| (name.clone(), Found::new(self, &entry)))
        };
        self.entries().filter_map(named).collect()
    }

    /// Packages for what somebody typed, best first.
    pub fn find(self: &Arc<Self>, words: &str) -> Vec<Found> {
        self.search(words).iter().map(|entry| Found::new(self, entry)).collect()
    }

    /// The package with exactly this name.
    pub fn get(&self, attribute: &str) -> Option<Entry<'_>> {
        self.entries().find(|entry| entry.attribute == attribute)
    }

    /// Whether there is this version of a package, however it is called inside of Nixpkgs.
    pub fn has(&self, name: &str, version: &str) -> bool {
        self.entries().any(|entry| entry.name == name && entry.version == version)
    }

    fn search(&self, words: &str) -> Vec<Entry<'_>> {
        let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
        let Some(first) = words.first() else { return Vec::new() };
        let whole = words.join("-");
        let mut found: Vec<(u32, Entry)> = Vec::new();
        let mut lower = String::new();
        for line in self.text.lines().skip(1) {
            lower.clear();
            lower.extend(line.chars().map(|letter| letter.to_ascii_lowercase()));
            if !words.iter().all(|word| lower.contains(word.as_str())) {
                continue;
            }
            let Some(entry) = entry(line) else { continue };
            let attribute = entry.attribute.to_ascii_lowercase();
            let last = attribute.rsplit('.').next().unwrap_or(&attribute);
            let mut rank = match () {
                () if attribute == whole => 0,
                () if last == whole => 20,
                () if attribute.starts_with(&whole) => 40,
                () if words.iter().all(|word| last.contains(word.as_str())) => 60,
                () if last.contains(first.as_str()) => 80,
                () if words
                    .iter()
                    .all(|word| entry.description.to_ascii_lowercase().contains(word.as_str())) =>
                {
                    100
                }
                () => 140,
            };
            // Parts of other things, such as libraries of a language, are rarely what people look for.
            rank += attribute.matches('.').count() as u32 * 30 + (attribute.len() as u32 / 4).min(9);
            rank += u32::from(entry.is_blocked) * 60 + u32::from(attribute.ends_with("-unwrapped")) * 60;
            found.push((rank, entry));
        }
        found.sort_by(|(left, a), (right, b)| left.cmp(right).then_with(|| a.attribute.cmp(b.attribute)));
        found.into_iter().map(|(_, entry)| entry).collect()
    }

    /// Which of these packages this list has a newer version of. That is a good guess and not the truth, because
    /// nobody knows from here how the system uses them.
    pub fn estimate(&self, installed: &Packages) -> Changes {
        let mut versions: HashMap<&str, Vec<(bool, &str)>> = HashMap::new();
        for entry in self.entries().filter(|entry| !entry.version.is_empty()) {
            if installed.0.contains_key(entry.name) {
                versions.entry(entry.name).or_default().push((entry.attribute == entry.name, entry.version));
            }
            if entry.attribute != entry.name && installed.0.contains_key(entry.attribute) {
                versions.entry(entry.attribute).or_default().push((true, entry.version));
            }
        }
        updates(installed, |name| versions.get(name).cloned().unwrap_or_default())
    }
}

/// Finds newer versions of what is installed. `found` tells which versions there are under a name, and
/// whether each of them is the usual one.
pub fn updates<'a>(installed: &Packages, found: impl Fn(&str) -> Vec<(bool, &'a str)>) -> Changes {
    let mut changes = Changes::default();
    for (name, package) in &installed.0 {
        let versions = found(name);
        let Some(old) = package.versions.iter().max_by(|a, b| compare(a, b)) else { continue };
        // "1.2-man" is a part of version 1.2.
        if versions.iter().any(|(_, version)| version == old || old.starts_with(&format!("{version}-"))) {
            continue;
        }
        if let Some(new) = successor(old, &versions) {
            changes.list.push(Change {
                name: name.clone(),
                kind: Kind::Updated,
                before: old.clone(),
                after: new.to_string(),
                growth: 0,
                is_chosen: installed.1.contains(name),
            });
        }
    }
    changes.sort();
    changes
}

/// Which of several versions most likely replaces the old one. Some packages exist several times, such as Python.
fn successor<'a>(old: &str, found: &[(bool, &'a str)]) -> Option<&'a str> {
    let line = |version: &str| version.split('.').take(2).map(str::to_string).collect::<Vec<_>>();
    // Nobody gets what is still being tested, such as the next kernel, who does not have something like that already.
    let is_test = |version: &str| ["rc", "alpha", "beta", "pre"].iter().any(|word| version.contains(word));
    let may_come = |&&(is_usual, version): &&(bool, &str)| is_usual || is_test(old) || !is_test(version);
    let is_newer = |(_, version): &&(bool, &str)| compare(version, old) == Ordering::Greater;
    let newer = || found.iter().filter(is_newer).filter(may_come);
    newer()
        .filter(|(_, version)| line(version) == line(old))
        .max_by(|(_, left), (_, right)| compare(left, right))
        .or_else(|| newer().find(|(is_usual, _)| *is_usual))
        .or_else(|| newer().max_by(|(_, left), (_, right)| compare(left, right)))
        .map(|(_, version)| *version)
}

/// Compares versions as Nix does: number by number, and a "pre" comes before everything.
pub fn compare(left: &str, right: &str) -> Ordering {
    let (mut left, mut right) = (parts(left), parts(right));
    loop {
        let (a, b) = match (left.next(), right.next()) {
            (None, None) => return Ordering::Equal,
            (a, b) => (a.unwrap_or(""), b.unwrap_or("")),
        };
        let order = match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(a), Ok(b)) => a.cmp(&b),
            _ if a == b => Ordering::Equal,
            _ if a == "pre" => Ordering::Less,
            _ if b == "pre" => Ordering::Greater,
            (Ok(_), _) => Ordering::Greater,
            (_, Ok(_)) => Ordering::Less,
            _ => a.cmp(b),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

fn parts(version: &str) -> impl Iterator<Item = &str> {
    version.split(['.', '-']).flat_map(|part| {
        let mut rest = part;
        std::iter::from_fn(move || {
            let first = rest.chars().next()?;
            let end = rest
                .find(|letter: char| letter.is_ascii_digit() != first.is_ascii_digit())
                .unwrap_or(rest.len());
            let (part, others) = rest.split_at(end);
            rest = others;
            Some(part)
        })
    })
}

fn entry(line: &str) -> Option<Entry<'_>> {
    let mut parts = line.splitn(6, '\t');
    let (attribute, name, version, flags) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let (page, description) = (parts.next()?, parts.next()?);
    let (is_free, is_blocked) = (!flags.contains('u'), flags.contains('b'));
    Some(Entry { attribute, name, version, is_free, is_blocked, page, description })
}

fn curl(url: &str, seconds: u32) -> Command {
    let mut command = Command::new("curl");
    command.args(["--silent", "--show-error", "--fail", "--location", "--proto", "=https"]);
    command.args(["--connect-timeout", "10", "--max-time", &seconds.to_string(), "--", url]);
    run::clean(&mut command);
    command
}

/// Gets a packed list and reads it while it arrives. The one of the packages would need half a gigabyte.
fn download<T>(url: &str, seconds: u32, read: impl FnOnce(&mut dyn Read) -> Result<T>) -> Result<T> {
    let mut command = curl(url, seconds);
    let mut download =
        command.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().context("Cannot start curl")?;
    let packed = download.stdout.take().context("no output")?;
    // The pipe is closed right after this line, so that curl also ends if the list was not read to its end.
    let read = read(&mut BufReader::with_capacity(1 << 17, brotli::Decompressor::new(packed, 1 << 16)));
    if !download.wait()?.success() {
        bail!("The list did not arrive");
    }
    read
}

/// What is kept of the list of packages.
struct Tables {
    index: String,
    details: details::Writer,
}

impl Tables {
    fn new(revision: &str, modules: HashMap<String, String>) -> Self {
        Self { index: format!("{FORMAT}\t{revision}\n"), details: details::Writer::new(revision, modules) }
    }
}

/// The outermost part: `{ "version": 2, "packages": { … } }`.
struct Document<'a>(&'a mut Tables);

impl<'de> DeserializeSeed<'de> for Document<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, source: D) -> Result<(), D::Error> {
        source.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Document<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a list of packages")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<(), M::Error> {
        while let Some(key) = map.next_key::<String>()? {
            if key == "packages" {
                map.next_value_seed(List(self.0))?;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(())
    }
}

struct List<'a>(&'a mut Tables);

impl<'de> DeserializeSeed<'de> for List<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, source: D) -> Result<(), D::Error> {
        source.deserialize_map(self)
    }
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    pname: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    meta: Meta,
}

/// The index needs the first ones. The others are only for the details, and a new form of one of them must not take the
/// search away, so they can be anything.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Meta {
    description: Option<String>,
    /// Text, or a list of texts.
    homepage: Value,
    unfree: bool,
    broken: bool,
    insecure: bool,
    pub(super) license: Value,
    pub(super) main_program: Value,
    pub(super) non_team_maintainers: Value,
    pub(super) teams: Value,
    pub(super) changelog: Value,
    pub(super) known_vulnerabilities: Value,
    pub(super) problems: Value,
    pub(super) long_description: Value,
    pub(super) source_provenance: Value,
    pub(super) position: Value,
}

impl<'de> Visitor<'de> for List<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("packages by name")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<(), M::Error> {
        let plain = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        while let Some((attribute, raw)) = map.next_entry::<String, Raw>()? {
            let meta = raw.meta;
            self.0.details.add(&attribute, &meta);
            let page = details::first(&meta.homepage).unwrap_or_default();
            let flags = [(meta.unfree, 'u'), (meta.broken || meta.insecure, 'b')];
            let flags: String = flags.iter().filter(|(is_set, _)| *is_set).map(|(_, flag)| *flag).collect();
            let description = plain(meta.description.as_deref().unwrap_or_default());
            let (name, version, page) = (plain(&raw.pname), plain(&raw.version), plain(page));
            let _ = writeln!(self.0.index, "{attribute}\t{name}\t{version}\t{flags}\t{page}\t{description}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::engine::store::Package;

    fn index() -> Index {
        let json = r#"{ "version": 2, "packages": {
            "firefox": { "pname": "firefox", "version": "162.0.1", "meta": { "description": "Web\n browser", "homepage": "https://a" } },
            "python3": { "pname": "python3", "version": "3.14.1", "meta": {} },
            "python313": { "pname": "python3", "version": "3.13.12", "meta": {} },
            "linux": { "pname": "linux", "version": "6.18.68", "meta": {} },
            "linux_latest": { "pname": "linux", "version": "7.3.9", "meta": {} },
            "vscode": { "pname": "vscode", "version": "1.2", "meta": { "unfree": true, "homepage": ["https://b", "https://c"] } },
            "emacsPackages.\"2048-game\"": { "pname": "2048-game", "version": "1", "meta": {} },
            "vimPlugins.firefox-nvim": { "pname": "firefox-nvim", "version": "1", "meta": { "description": "For the browser" } }
        } }"#;
        let mut tables = Tables::new("abc", HashMap::new());
        Document(&mut tables).deserialize(&mut serde_json::Deserializer::from_str(json)).unwrap();
        Index::parse(tables.index).unwrap()
    }

    #[test]
    fn searching() {
        let index = index();
        let names = |words| index.search(words).iter().map(|entry| entry.attribute).collect::<Vec<_>>();
        assert_eq!(names("Firefox"), ["firefox", "vimPlugins.firefox-nvim"]);
        assert_eq!(names("web browser"), ["firefox"]);
        assert!(names(" ").is_empty());
        let code = index.get("vscode").unwrap();
        assert_eq!((code.is_free, code.page), (false, "https://b"));
        assert_eq!(index.get("firefox").unwrap().description, "Web browser");
    }

    #[test]
    fn packages_that_are_kept() {
        let index = Arc::new(index());
        let found = index.find("browser");
        assert_eq!((found[0].entry().attribute, found[0].revision()), ("firefox", "abc"));
        let names =
            ["vscode", "vimPlugins.firefox-nvim", "emacsPackages.2048-game", "gone"].map(String::from);
        let picked = index.pick(&HashSet::from(names));
        assert_eq!(picked["vscode"].entry().version, "1.2");
        assert_eq!(picked["emacsPackages.2048-game"].entry().attribute, "emacsPackages.\"2048-game\"");
        assert!(picked.contains_key("vimPlugins.firefox-nvim") && !picked.contains_key("gone"));
        assert!(picked["vscode"] == index.find("vscode")[0] && picked["vscode"] != found[0]);
        assert_eq!(index.count(), 8);
    }

    #[test]
    fn guessing_the_next_version() {
        let mut installed = Packages::default();
        for (name, version) in
            [("firefox", "155.0"), ("python3", "3.13.9"), ("linux", "7.2.2"), ("vscode", "1.2"), ("own", "1")]
        {
            let package = Package { versions: BTreeSet::from([version.to_string()]), ..Default::default() };
            installed.0.insert(name.into(), package);
        }
        let changes = index().estimate(&installed);
        let list: Vec<_> = changes.list.iter().map(|c| (c.name.as_str(), c.after.as_str())).collect();
        assert_eq!(list, [("firefox", "162.0.1"), ("linux", "7.3.9"), ("python3", "3.13.12")]);
    }

    #[test]
    fn what_is_still_tested_is_no_guess() {
        let kernels = [(false, "7.3.4"), (false, "7.4-rc2"), (true, "6.18.9")];
        assert_eq!(successor("7.2.2", &kernels), Some("7.3.4"));
        assert_eq!(successor("7.4-rc1", &kernels), Some("7.4-rc2"));
        // The usual one is what everybody gets.
        assert_eq!(successor("1.0", &[(true, "2.0-beta3")]), Some("2.0-beta3"));
    }

    #[test]
    fn order_of_versions() {
        for (left, right) in [("1.9", "1.10"), ("1.0", "1.0.1"), ("2.0pre1", "2.0"), ("1.0-beta", "1.0.1")] {
            assert_eq!(compare(left, right), Ordering::Less, "{left} {right}");
        }
        assert_eq!(compare("1.0", "1.0"), Ordering::Equal);
    }

    #[test]
    fn only_real_channels() {
        assert!(is_channel("nixos-unstable") && is_channel("nixos-26.11"));
        assert!(!is_channel("master") && !is_channel("nixos-../x"));
    }
}
