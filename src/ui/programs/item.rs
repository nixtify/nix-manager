//! What stands in the list: the programs of the configuration by category, those of this user only, and what a search
//! has found.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::engine::{
    draft::Wanted,
    index::Found,
    listfile::plain_name,
    lists::{Lists, Program, State},
    lock::Origin,
    profiles::Entry,
    store::Packages,
};

/// The group of the programs that are in no list.
const MINE: &str = "Yours";
const LEAVING: &str = "Taken out";
/// Where everything is that nobody here has.
const NIXPKGS: &str = "In Nixpkgs";

/// Which program somebody means. The same package can be in the configuration and once more in the profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// By its name in a list.
    Package(String),
    /// By its name in the profile of this user.
    Mine(String),
}

impl Key {
    /// For the list, which knows its rows by a text.
    pub fn text(&self) -> String {
        match self {
            Self::Package(name) => format!("package {name}"),
            Self::Mine(name) => format!("mine {name}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    On,
    Off,
    /// It is in no list, so there is nothing to switch.
    None,
}

/// What is special about a program. Most have nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sign {
    None,
    NotBuilt,
    /// The next build takes it out.
    Leaves,
    /// It is on but not in the system, and why.
    LeftOut(String),
    /// There is something newer, with its version if that is known.
    News(Option<String>),
    /// It stays at one revision for ever.
    Locked,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub key: Key,
    pub id: String,
    pub name: String,
    pub version: String,
    pub about: String,
    /// Its category, or where it is if it is in no list.
    pub place: String,
    /// The first one of its place, so that this is written only once.
    pub is_first: bool,
    pub switch: Switch,
    pub sign: Sign,
}

impl Item {
    fn new(key: Key, name: &str) -> Self {
        Self {
            id: key.text(),
            key,
            name: name.into(),
            version: String::new(),
            about: String::new(),
            place: String::new(),
            is_first: false,
            switch: Switch::None,
            sign: Sign::None,
        }
    }

    /// What the index knows. The version that is in the system says more than the newest one.
    fn with(mut self, found: Option<&Found>, installed: Option<&Packages>) -> Self {
        let Some(entry) = found.map(Found::entry) else { return self };
        self.about = entry.description.into();
        if self.version.is_empty() {
            let version = installed.and_then(|installed| version(installed, entry.name));
            self.version = version.unwrap_or_else(|| entry.version.into());
        }
        self
    }
}

/// The version that is in the system.
pub fn version(installed: &Packages, name: &str) -> Option<String> {
    installed.0.get(name)?.versions.last().cloned()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Mine,
    News,
    LeftOut,
}

impl Filter {
    pub const ALL: [Self; 4] = [Self::All, Self::Mine, Self::News, Self::LeftOut];

    pub fn name(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Mine => MINE,
            Self::News => "Updates",
            Self::LeftOut => "Left out",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::All => "Everything that you have chosen",
            Self::Mine => "Programs that are not in the configuration of the system",
            Self::News => "Programs of yours that have something new",
            Self::LeftOut => "Programs that are on, but could not be built",
        }
    }

    pub fn takes(self, item: &Item) -> bool {
        match self {
            Self::All => true,
            Self::Mine => matches!(item.key, Key::Mine(_)),
            Self::News => matches!(item.sign, Sign::News(_)),
            Self::LeftOut => matches!(item.sign, Sign::LeftOut(_)),
        }
    }
}

/// Everything that the list is made of.
pub struct Sources<'a> {
    pub lists: Option<&'a Lists>,
    pub wanted: &'a Wanted,
    pub mine: &'a [Entry],
    pub news: &'a BTreeMap<String, Option<String>>,
    /// What the index knows about the programs, by their name in a list.
    pub known: &'a HashMap<String, Found>,
    pub installed: Option<&'a Packages>,
}

impl Sources<'_> {
    /// All programs that somebody has chosen, in their groups.
    pub fn chosen(&self) -> Vec<Item> {
        let programs = self.lists.map(|lists| lists.programs.as_slice()).unwrap_or_default();
        let names: BTreeSet<&str> = programs
            .iter()
            .map(|one| one.name.as_str())
            .chain(self.wanted.programs.keys().map(String::as_str))
            .collect();
        let mut items: Vec<Item> = names.into_iter().map(|name| self.package(name)).collect();
        items.sort_by_cached_key(|item| (item.place.to_lowercase(), item.name.to_lowercase()));
        let leaving = self.lists.map(|lists| lists.leaving.as_slice()).unwrap_or_default();
        let is_back = |name: &&String| self.wanted.programs.contains_key(*name);
        items.extend(leaving.iter().filter(|name| !is_back(name)).map(|name| {
            let item = Item::new(Key::Package(name.clone()), name).with(self.known.get(name), self.installed);
            Item { place: LEAVING.into(), sign: Sign::Leaves, ..item }
        }));
        items.extend(self.mine.iter().map(|entry| self.mine(entry)));
        group(&mut items);
        items
    }

    /// What a search has found. What is there already comes first.
    pub fn found(&self, found: &[Found], most: usize) -> Vec<Item> {
        let mut items: Vec<Item> = found.iter().take(most).map(|one| self.result(one)).collect();
        items.sort_by_key(|item| item.place == NIXPKGS);
        group(&mut items);
        items
    }

    fn result(&self, found: &Found) -> Item {
        let entry = found.entry();
        let name = plain_name(entry.attribute).unwrap_or_else(|| entry.attribute.into());
        let is_listed = self.program(&name).is_some() || self.wanted.programs.contains_key(&name);
        if is_listed {
            return self.package(&name).with(Some(found), self.installed);
        }
        if let Some(mine) = self.mine.iter().find(|one| is_nixpkgs(one) && one.short() == entry.attribute) {
            return self.mine(mine).with(Some(found), None);
        }
        let mut item = Item::new(Key::Package(name.clone()), &name);
        if self.installed.is_some_and(|installed| installed.1.contains(entry.name))
            && is_main(&name, entry.name)
        {
            item.place = "In your system".into();
            return item.with(Some(found), self.installed);
        }
        item.place = NIXPKGS.into();
        item.with(Some(found), None)
    }

    fn program(&self, name: &str) -> Option<&Program> {
        self.lists?.programs.iter().find(|program| program.name == name)
    }

    fn package(&self, name: &str) -> Item {
        let (known, wish) = (self.program(name), self.wanted.programs.get(name));
        let item = Item::new(Key::Package(name.into()), name).with(self.known.get(name), self.installed);
        let line = wish.and_then(|wish| wish.line.as_ref()).or(known.map(|program| &program.line));
        let Some(line) = line else { return item };
        let switch = if line.is_on { Switch::On } else { Switch::Off };
        let sign = match (wish, known.map(|program| &program.state)) {
            (Some(wish), _) if wish.line.is_none() => Sign::Leaves,
            (Some(_), _) | (None, Some(State::NotBuilt)) => Sign::NotBuilt,
            (None, Some(State::LeftOut(reason))) => Sign::LeftOut(reason.clone()),
            _ => Sign::None,
        };
        let place = if line.category.is_empty() { "No category".into() } else { line.category.clone() };
        Item { place, switch, sign, ..item }
    }

    fn mine(&self, entry: &Entry) -> Item {
        let known = is_nixpkgs(entry).then(|| self.known.get(&plain_name(entry.short())?)).flatten();
        let item = Item {
            version: entry.version.clone(),
            about: entry.source.clone(),
            ..Item::new(Key::Mine(entry.name.clone()), &entry.name)
        };
        let sign = match (self.news.get(&entry.name), &entry.origin) {
            (Some(version), _) => Sign::News(version.clone()),
            (None, Origin::Fixed) => Sign::Locked,
            _ => Sign::None,
        };
        Item { place: MINE.into(), sign, ..item.with(known, None) }
    }
}

/// How a list would call it. Nothing for a program that does not come from Nixpkgs.
pub fn package(key: &Key, mine: &[Entry]) -> Option<String> {
    match key {
        Key::Package(name) => Some(name.clone()),
        Key::Mine(name) => {
            let entry = mine.iter().find(|entry| entry.name == *name).filter(|entry| is_nixpkgs(entry))?;
            plain_name(entry.short())
        }
    }
}

/// Other sources can call something the same that is something else.
pub fn is_nixpkgs(entry: &Entry) -> bool {
    entry.attribute.starts_with("legacyPackages.")
}

/// Several packages of the index have the same name in the store, such as all versions of Python. Without this, all of
/// them would be in the system.
fn is_main(attribute: &str, name: &str) -> bool {
    attribute.eq_ignore_ascii_case(name)
}

pub fn group(items: &mut [Item]) {
    let mut last: Option<String> = None;
    for item in items {
        item.is_first = last.as_ref() != Some(&item.place);
        last = Some(item.place.clone());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::engine::{draft::Wish, index::Index, lists::Line, store::Package};

    fn line(category: &str, is_on: bool) -> Line {
        Line { list: "packages.toml".into(), category: category.into(), is_on }
    }

    fn lists() -> Lists {
        let program = |name: &str, category: &str, is_on: bool, state: State| {
            let line = line(category, is_on);
            Program { name: name.into(), line, others: Vec::new(), state }
        };
        let mut lists = Lists::default();
        lists.programs = vec![
            program("mpv", "Media", true, State::Built),
            program("vlc", "Media", false, State::Built),
            program("fd", "Tools", true, State::NotBuilt),
            program("gone", "Tools", true, State::LeftOut("is not in Nixpkgs".into())),
        ];
        lists.leaving = vec!["gimp".into()];
        lists
    }

    fn entry(name: &str, attribute: &str, origin: Origin) -> Entry {
        let (name, attribute) = (name.to_string(), attribute.to_string());
        Entry {
            name,
            attribute,
            version: "1.0".into(),
            origin,
            source: "a source".into(),
            ..Entry::default()
        }
    }

    /// Mpv, a program of the same name from somewhere else, and one from a source that never changes.
    fn mine() -> Vec<Entry> {
        let source = || Origin::Git { url: "https://example.org/a".into(), branch: None };
        vec![
            entry("mpv", "legacyPackages.x86_64-linux.mpv", source()),
            entry("fd", "packages.x86_64-linux.fd", source()),
            entry("hello", "legacyPackages.x86_64-linux.hello", Origin::Fixed),
        ]
    }

    fn index() -> Arc<Index> {
        let row = |name: &str| format!("{name}\t{name}\t2.0\t\t\tAbout {name} app\n");
        let names = ["fd", "gimp", "hello", "jq", "mpv", "ripgrep"].map(row).concat();
        let text = format!("nix-manager packages 1\tabc\n{names}");
        Arc::new(Index::parse(text).unwrap())
    }

    /// Everything that a row says, in short.
    fn rows(items: &[Item]) -> Vec<String> {
        let row = |item: &Item| {
            let place = if item.is_first { item.place.as_str() } else { "" };
            let sign = match &item.sign {
                Sign::None => String::new(),
                sign => format!(" {sign:?}"),
            };
            format!("{place}|{:?} {} {}{sign}", item.switch, item.name, item.version)
        };
        items.iter().map(row).collect()
    }

    #[test]
    fn what_somebody_has() {
        let (lists, mine, known) = (lists(), mine(), HashMap::new());
        let news = BTreeMap::from([("mpv".to_string(), Some("2.0".to_string()))]);
        let mut wanted = Wanted::default();
        let wish = |line: Option<Line>| Wish { line, allow: None };
        wanted.programs.insert("krita".into(), wish(Some(line("Art", true))));
        wanted.programs.insert("vlc".into(), wish(None));
        let mut package = Package::default();
        package.versions.insert("0.9".into());
        let installed = Packages(BTreeMap::from([("mpv".to_string(), package)]), BTreeSet::new());
        let known_mpv = index().find("mpv").remove(0);
        let sources = |known| Sources {
            lists: Some(&lists),
            wanted: &wanted,
            mine: &mine,
            news: &news,
            known,
            installed: Some(&installed),
        };
        let wanted_rows = [
            "Art|On krita  NotBuilt",
            "Media|On mpv ",
            "|Off vlc  Leaves",
            "Tools|On fd  NotBuilt",
            "|On gone  LeftOut(\"is not in Nixpkgs\")",
            "Taken out|None gimp  Leaves",
            "Yours|None mpv 1.0 News(Some(\"2.0\"))",
            "|None fd 1.0",
            "|None hello 1.0 Locked",
        ];
        let items = sources(&known).chosen();
        assert_eq!(rows(&items), wanted_rows);
        let count = |filter: Filter| items.iter().filter(|item| filter.takes(item)).count();
        assert_eq!(Filter::ALL.map(count), [9, 3, 1, 1]);
        // What the system has says more than the newest version.
        let known = HashMap::from([("mpv".to_string(), known_mpv)]);
        let items = sources(&known).chosen();
        assert_eq!(
            (rows(&items)[1].as_str(), items[1].about.as_str()),
            ("Media|On mpv 0.9", "About mpv app")
        );
    }

    #[test]
    fn what_a_search_finds() {
        let (lists, mine) = (lists(), mine());
        let installed = Packages(BTreeMap::new(), BTreeSet::from(["ripgrep".to_string()]));
        let sources = Sources {
            lists: Some(&lists),
            wanted: &Wanted::default(),
            mine: &mine,
            news: &BTreeMap::new(),
            known: &HashMap::new(),
            installed: Some(&installed),
        };
        let found = index().find("app");
        assert_eq!(
            rows(&sources.found(&found, 500)),
            [
                "Tools|On fd 2.0 NotBuilt",
                "Media|On mpv 2.0",
                "Yours|None hello 1.0 Locked",
                "In your system|None ripgrep 2.0",
                "In Nixpkgs|None jq 2.0",
                "|None gimp 2.0",
            ]
        );
        assert_eq!(sources.found(&found, 2).len(), 2);
    }

    #[test]
    fn how_a_list_calls_it() {
        let mine = mine();
        let name = |key: Key| package(&key, &mine);
        assert_eq!(name(Key::Package("jq".into())).as_deref(), Some("jq"));
        assert_eq!(name(Key::Mine("mpv".into())).as_deref(), Some("mpv"));
        assert_eq!((name(Key::Mine("fd".into())), name(Key::Mine("nobody".into()))), (None, None));
    }
}
