//! What stands in the list: the programs of the configuration by category, those of this user only, and what a search
//! has found.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::engine::{
    draft::Wanted,
    index::Found,
    listfile::plain_name,
    lists::{Lists, Program, Release, State},
    lock::Origin,
    pictures::{self, Pictures},
    profiles::Entry,
    store::Packages,
};

/// Programs that stand together, in this order.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// Programs of this user with something new, before everything else.
    Updates,
    /// A category of the lists. Empty for programs above all of them.
    Category(String),
    Leaving,
    /// Not in the configuration.
    Mine,
    /// What a search has found, on this computer and everywhere else.
    Here,
    #[default]
    Nixpkgs,
}

impl Group {
    fn name(&self) -> &str {
        match self {
            Self::Updates => "Updates",
            Self::Category(name) if name.is_empty() => "No category",
            Self::Category(name) => name,
            Self::Leaving => "Taken out",
            Self::Mine => "Only for you",
            Self::Here => "On this computer",
            Self::Nixpkgs => "In Nixpkgs",
        }
    }

    /// Large and small letters are the same for people.
    fn order(&self) -> Self {
        match self {
            Self::Category(name) => Self::Category(name.to_lowercase()),
            other => other.clone(),
        }
    }
}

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
    /// There is something newer, with its version if that is known.
    News(Option<String>),
    /// It stays at one revision for ever.
    Locked,
    /// It comes from another release than the rest of the system.
    From(Release),
    /// A search has found something that is here already, and where that is.
    Here(&'static str),
    NotFree,
    Broken,
}

/// What the button of a row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    Install,
    Update,
    On,
    Off,
    Keep,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub key: Key,
    pub id: String,
    pub name: String,
    pub icon: Option<pictures::File>,
    pub version: String,
    pub about: String,
    pub group: Group,
    pub switch: Switch,
    pub sign: Sign,
}

impl Item {
    fn new(key: Key, name: &str) -> Self {
        Self {
            id: key.text(),
            key,
            name: name.into(),
            icon: None,
            version: String::new(),
            about: String::new(),
            group: Group::default(),
            switch: Switch::None,
            sign: Sign::None,
        }
    }

    /// What its row says at the end, and more about that.
    pub fn says(&self) -> (&'static str, &'static str) {
        match &self.sign {
            Sign::None if self.switch == Switch::Off => ("off", ""),
            Sign::NotBuilt if self.switch == Switch::Off => ("off", "It is not there after the next rebuild"),
            // Its button says enough.
            Sign::None | Sign::News(_) => ("", ""),
            Sign::NotBuilt => ("not here yet", "It comes with the next system that you build and switch to"),
            Sign::Leaves => ("goes away", "The next rebuild takes it out of your system"),
            Sign::Locked => ("locked", "It is installed from one fixed revision, so it never gets an update"),
            Sign::From(release) => {
                (release.name(), "It comes from another release than the rest of your system")
            }
            Sign::Here(place) => (place, ""),
            Sign::NotFree => ("not free", "Its licence has to be allowed first"),
            Sign::Broken => ("broken", "Nix does not build it right now"),
        }
    }

    pub fn offer(&self) -> Option<Offer> {
        match (&self.sign, self.switch) {
            (Sign::News(_), _) => Some(Offer::Update),
            (Sign::Leaves, _) => Some(Offer::Keep),
            (_, Switch::On) => Some(Offer::Off),
            (_, Switch::Off) => Some(Offer::On),
            (Sign::None, Switch::None) if self.group == Group::Nixpkgs => Some(Offer::Install),
            _ => None,
        }
    }
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// The name of a group, with the number of programs below it.
    Title {
        id: String,
        name: String,
        count: usize,
    },
    Program(Item),
}

/// Puts the name of each group above it.
pub fn rows(items: Vec<Item>) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut items = items.into_iter().peekable();
    while let Some(group) = items.peek().map(|item| item.group.clone()) {
        let own: Vec<_> = std::iter::from_fn(|| items.next_if(|item| item.group == group)).collect();
        // No program has a slash in its key.
        let title = Row::Title { id: format!("/{group:?}"), name: group.name().into(), count: own.len() };
        rows.push(title);
        rows.extend(own.into_iter().map(Row::Program));
    }
    rows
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
    Broken,
}

impl Filter {
    pub const ALL: [Self; 4] = [Self::All, Self::Mine, Self::News, Self::Broken];

    pub fn name(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Mine => "Only for you",
            Self::News => "Updates",
            Self::Broken => "Broken",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::All => "Everything that you have chosen",
            Self::Mine => "Programs that are not in the configuration of the system",
            Self::News => "Programs of yours that have something new",
            Self::Broken => "Programs that Nix does not build right now",
        }
    }

    pub fn takes(self, item: &Item) -> bool {
        match self {
            Self::All => true,
            Self::Mine => matches!(item.key, Key::Mine(_)),
            Self::News => matches!(item.sign, Sign::News(_)),
            Self::Broken => item.sign == Sign::Broken,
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
    pub pictures: Option<&'a Pictures>,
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
        let leaving = self.lists.map(|lists| lists.leaving.as_slice()).unwrap_or_default();
        let is_back = |name: &&String| self.wanted.programs.contains_key(*name);
        items.extend(leaving.iter().filter(|name| !is_back(name)).map(|name| {
            let item = self.known(Item::new(Key::Package(name.clone()), name), self.known.get(name), true);
            Item { group: Group::Leaving, sign: Sign::Leaves, ..item }
        }));
        items.extend(self.mine.iter().map(|entry| self.mine(entry)));
        items.sort_by_cached_key(|item| (item.group.order(), item.name.to_lowercase()));
        items
    }

    /// What a search has found. What is there already comes first.
    pub fn found(&self, found: &[Found], most: usize) -> Vec<Item> {
        let mut items: Vec<Item> = found.iter().take(most).map(|one| self.result(one)).collect();
        items.sort_by_key(|item| item.group == Group::Nixpkgs);
        items
    }

    fn result(&self, found: &Found) -> Item {
        let entry = found.entry();
        let name = plain_name(entry.attribute).unwrap_or_else(|| entry.attribute.into());
        let here = |item: Item, place: &'static str| {
            let is_quiet = matches!(item.sign, Sign::None | Sign::From(_));
            let sign = if is_quiet { Sign::Here(place) } else { item.sign };
            Item { group: Group::Here, sign, ..item }
        };
        if self.program(&name).is_some() || self.wanted.programs.contains_key(&name) {
            let item = self.known(self.package(&name), Some(found), true);
            let place = if item.switch == Switch::On { "installed" } else { "off" };
            return here(item, place);
        }
        if let Some(mine) = self.mine.iter().find(|one| is_nixpkgs(one) && one.short() == entry.attribute) {
            return here(self.known(self.mine(mine), Some(found), false), "only for you");
        }
        let item = Item::new(Key::Package(name.clone()), &name);
        let is_brought = self.installed.is_some_and(|installed| installed.1.contains(entry.name))
            && is_main(&name, entry.name);
        if is_brought {
            return here(self.known(item, Some(found), true), "in your system");
        }
        let sign = match () {
            () if entry.is_blocked => Sign::Broken,
            () if !entry.is_free => Sign::NotFree,
            () => Sign::None,
        };
        Item { sign, ..self.known(item, Some(found), false) }
    }

    fn program(&self, name: &str) -> Option<&Program> {
        self.lists?.programs.iter().find(|program| program.name == name)
    }

    fn package(&self, name: &str) -> Item {
        let (known, wish) = (self.program(name), self.wanted.programs.get(name));
        let is_blocked = self.known.get(name).is_some_and(|found| found.entry().is_blocked);
        let item = self.known(Item::new(Key::Package(name.into()), name), self.known.get(name), true);
        let line = wish.and_then(|wish| wish.line.as_ref()).or(known.map(|program| &program.line));
        let Some(line) = line else { return item };
        let release = line.form.release();
        // The index is that of the system, and does not know what another release has.
        let version = if release.is_some() { self.here(name).unwrap_or_default() } else { item.version };
        let switch = if line.is_on { Switch::On } else { Switch::Off };
        let sign = match (wish, known.map(|program| &program.state)) {
            (Some(wish), _) if wish.line.is_none() => Sign::Leaves,
            (Some(_), _) | (None, Some(State::NotBuilt)) => Sign::NotBuilt,
            // An update cannot bring it.
            _ if is_blocked && line.is_on && release.is_none() => Sign::Broken,
            _ => release.map_or(Sign::None, Sign::From),
        };
        Item { group: Group::Category(line.category.clone()), version, switch, sign, ..item }
    }

    /// The version of a package in the system.
    fn here(&self, name: &str) -> Option<String> {
        version(self.installed?, self.known.get(name)?.entry().name)
    }

    fn mine(&self, entry: &Entry) -> Item {
        let known = is_nixpkgs(entry).then(|| self.known.get(&plain_name(entry.short())?)).flatten();
        let item = Item {
            version: entry.version.clone(),
            about: entry.source.clone(),
            ..Item::new(Key::Mine(entry.name.clone()), &entry.name)
        };
        let (group, sign) = match (self.news.get(&entry.name), &entry.origin) {
            (Some(version), _) => (Group::Updates, Sign::News(version.clone())),
            (None, Origin::Fixed) => (Group::Mine, Sign::Locked),
            _ => (Group::Mine, Sign::None),
        };
        Item { group, sign, ..self.known(item, known, false) }
    }

    /// Adds what the index knows. The version that is in the system says more than the newest one.
    fn known(&self, mut item: Item, found: Option<&Found>, is_in_system: bool) -> Item {
        let Some(entry) = found.map(Found::entry) else { return item };
        item.about = entry.description.into();
        item.icon = self.pictures.and_then(|pictures| pictures.of(entry.attribute)?.icon.clone());
        if item.version.is_empty() {
            let installed = self.installed.filter(|_| is_in_system);
            let version = installed.and_then(|installed| version(installed, entry.name));
            item.version = version.unwrap_or_else(|| entry.version.into());
        }
        item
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::engine::{
        draft::Wish,
        index::Index,
        lists::{Form, Line},
        store::Package,
    };

    fn line(category: &str, is_on: bool) -> Line {
        Line { list: "programs.nix".into(), category: category.into(), is_on, form: Form::default() }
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
            program("xapp", "Tools", true, State::Unknown),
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
        let others = "steam\tsteam\t1\tu\t\tapp\nxapp\txapp\t1\tb\t\tapp\n";
        let text = format!("nix-manager packages 1\tabc\n{names}{others}");
        Arc::new(Index::parse(text).unwrap())
    }

    /// Everything that the rows say, in short.
    fn told(items: &[Item]) -> Vec<String> {
        let row = |row: &Row| match row {
            Row::Title { name, count, .. } => format!("{name} {count}"),
            Row::Program(item) => {
                let sign = match &item.sign {
                    Sign::None => String::new(),
                    sign => format!(" {sign:?}"),
                };
                let offer = item.offer().map(|offer| format!(" [{offer:?}]")).unwrap_or_default();
                format!("- {} {}{sign}{offer}", item.name, item.version)
            }
        };
        rows(items.to_vec()).iter().map(row).collect()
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
            pictures: None,
        };
        let wanted_rows = [
            "Updates 1",
            "- mpv 1.0 News(Some(\"2.0\")) [Update]",
            "Art 1",
            "- krita  NotBuilt [Off]",
            "Media 2",
            "- mpv  [Off]",
            "- vlc  Leaves [Keep]",
            "Tools 2",
            "- fd  NotBuilt [Off]",
            "- xapp  [Off]",
            "Taken out 1",
            "- gimp  Leaves [Keep]",
            "Only for you 2",
            "- fd 1.0",
            "- hello 1.0 Locked",
        ];
        let items = sources(&known).chosen();
        assert_eq!(told(&items), wanted_rows);
        let mut stable = Wanted::default();
        let line = Line { form: Form::Package(Some(Release::Stable)), ..line("Media", true) };
        stable.programs.insert("jq".into(), Wish { line: Some(line), allow: None });
        let jq = HashMap::from([("jq".to_string(), index().find("jq").remove(0))]);
        let item = Sources { wanted: &stable, ..sources(&jq) }.package("jq");
        assert_eq!((item.version.as_str(), item.about.as_str()), ("", "About jq app"));
        let count = |filter: Filter| items.iter().filter(|item| filter.takes(item)).count();
        assert_eq!(Filter::ALL.map(count), [9, 3, 1, 0]);
        // What the system has says more than the newest version.
        let broken = index().find("xapp").remove(0);
        let known = HashMap::from([("mpv".to_string(), known_mpv), ("xapp".to_string(), broken)]);
        let items = sources(&known).chosen();
        assert_eq!((told(&items)[5].as_str(), items[2].about.as_str()), ("- mpv 0.9 [Off]", "About mpv app"));
        assert_eq!(told(&items)[9], "- xapp 1 Broken [Off]");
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
            pictures: None,
        };
        let found = index().find("app");
        assert_eq!(
            told(&sources.found(&found, 500)),
            [
                "On this computer 5",
                "- fd 2.0 NotBuilt [Off]",
                "- mpv 2.0 Here(\"installed\") [Off]",
                "- hello 1.0 Locked",
                "- ripgrep 2.0 Here(\"in your system\")",
                "- xapp 1 Here(\"installed\") [Off]",
                "In Nixpkgs 3",
                "- jq 2.0 [Install]",
                "- gimp 2.0 [Install]",
                "- steam 1 NotFree",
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
