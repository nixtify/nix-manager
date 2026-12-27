//! The program that is chosen: what it is and where it stands, as far as that is known without asking anybody.

use std::collections::BTreeMap;

use super::{
    data::Data,
    programs::{self, Key, is_nixpkgs, version},
};
use crate::engine::{
    check,
    details::{Caution, Details, Part},
    draft::{Wanted, Wish},
    index::Found,
    listfile::plain_name,
    lists::{Form, Line, Lists, State},
    modules,
    pictures::Look,
    profiles::Entry,
    store::Packages,
    weight::Weight,
};

/// Where a program goes if there is no category yet.
const FIRST: &str = "Programs";

#[derive(Clone, Debug, PartialEq)]
pub enum Standing {
    /// In a list, the way it is after the next build.
    Listed { line: Line, state: State },
    /// The next build takes it out of this line.
    Leaving(Line),
    /// In the profile of this user, with the news about it and what its source has said.
    Mine { entry: Box<Entry>, news: Option<Option<String>>, source: check::State },
    /// Nobody has chosen it.
    Free,
}

#[derive(Clone, PartialEq)]
pub struct Subject {
    pub name: String,
    pub found: Option<Found>,
    pub standing: Standing,
    /// The version that is here, or nothing.
    pub version: Option<String>,
    /// The list of packages is there, and has nothing with this name.
    pub is_unknown: bool,
    /// Whether NixOS would install it, as far as its licence goes.
    pub is_allowed: bool,
    /// The other place that has it as well.
    pub is_twice: bool,
    /// Its icon and screenshots, if there are any.
    pub look: Option<Look>,
}

/// Everything that a subject is made of.
pub struct Known<'a> {
    pub data: &'a Data,
    pub wanted: &'a Wanted,
    pub installed: Option<&'a Packages>,
    /// Whether the list of packages is there.
    pub has_index: bool,
}

impl Subject {
    /// `about` finds a program in the list of packages, by its name in a list.
    pub fn new(known: &Known, key: &Key, about: impl Fn(&str) -> Option<Found>) -> Self {
        let Known { data, wanted, installed, has_index } = *known;
        let lists = data.home.lists();
        let found = programs::package(key, &data.programs).and_then(|name| about(&name));
        let (name, standing) = match key {
            Key::Package(name) => (name.clone(), standing(lists, name, wanted.programs.get(name))),
            Key::Mine(name) => {
                let entry = data.programs.iter().find(|entry| entry.name == *name);
                let mine = |entry: &Entry| Standing::Mine {
                    source: data.check.state(&entry.origin, &entry.revision),
                    entry: Box::new(entry.clone()),
                    news: data.program_news.get(name).cloned(),
                };
                (name.clone(), entry.map_or(Standing::Free, mine))
            }
        };
        let entry = found.as_ref().map(Found::entry);
        let in_system =
            installed.zip(entry.as_ref()).and_then(|(installed, entry)| version(installed, entry.name));
        let is_twice = match &standing {
            Standing::Mine { entry, .. } => {
                is_nixpkgs(entry) && lists.is_some_and(|lists| lists.find(entry.short()).is_some())
            }
            Standing::Listed { .. } => data
                .programs
                .iter()
                .any(|entry| is_nixpkgs(entry) && plain_name(entry.short()).as_ref() == Some(&name)),
            _ => false,
        };
        Self {
            is_allowed: entry
                .as_ref()
                .is_none_or(|entry| lists.map_or(entry.is_free, |lists| lists.allows(entry))),
            version: match &standing {
                Standing::Mine { entry, .. } => Some(entry.version.clone()),
                _ => in_system,
            },
            is_unknown: found.is_none() && has_index,
            name,
            found,
            standing,
            is_twice,
            look: None,
        }
    }
}

fn standing(lists: Option<&Lists>, name: &str, wish: Option<&Wish>) -> Standing {
    let known = lists.and_then(|lists| lists.programs.iter().find(|program| program.name == name));
    match (wish, known) {
        (Some(wish), known) => match (&wish.line, known) {
            (Some(line), _) => Standing::Listed { line: line.clone(), state: State::NotBuilt },
            (None, Some(program)) => Standing::Leaving(program.line.clone()),
            (None, None) => Standing::Free,
        },
        (None, Some(program)) => Standing::Listed { line: program.line.clone(), state: program.state },
        (None, None) => Standing::Free,
    }
}

impl Subject {
    /// Whether something of it is installed.
    pub fn is_here(&self) -> bool {
        match &self.standing {
            Standing::Mine { entry, .. } => !entry.paths.is_empty(),
            _ => self.version.is_some(),
        }
    }

    /// Nix does not build it, or nobody knows what it is.
    pub fn is_blocked(&self) -> bool {
        self.found.as_ref().is_none_or(|found| found.entry().is_blocked)
    }

    /// Empty if it is not known, as for a program from another release.
    fn newest(&self) -> &str {
        if matches!(&self.standing, Standing::Listed { line, .. } if line.form.release().is_some()) {
            return "";
        }
        self.found.as_ref().map(|found| found.entry().version).unwrap_or_default()
    }

    /// The version that is here or would come, and the next one if there is one.
    pub fn version(&self, weight: Option<&Weight>) -> String {
        let now = self.version.as_deref().or(weight.map(|weight| weight.version.as_str()));
        let now = now.filter(|now| !now.is_empty()).unwrap_or(self.newest());
        match &self.standing {
            Standing::Mine { news: Some(Some(next)), .. } => format!("{now} → {next}"),
            _ => now.into(),
        }
    }

    /// Where it stands, in a few words.
    pub fn state(&self) -> String {
        let later = match &self.version {
            Some(now) if now != self.newest() && !self.newest().is_empty() => {
                format!(", {} after an update", self.newest())
            }
            _ => String::new(),
        };
        match &self.standing {
            Standing::Listed { line: Line { is_on: false, .. }, state } => match state {
                State::NotBuilt => "off after the next rebuild".into(),
                _ => "switched off".into(),
            },
            Standing::Listed { state: State::NotBuilt, .. } => "comes with the next rebuild".into(),
            Standing::Listed { state: State::Unknown, .. } if self.version.is_none() => {
                "in your configuration".into()
            }
            Standing::Listed { .. } => format!("in your system{later}"),
            Standing::Leaving(_) => "goes away with the next rebuild".into(),
            Standing::Mine { news, source, .. } => {
                let words = match (news, source) {
                    // Its version says that already.
                    (Some(Some(_)), _) => return "only for you".into(),
                    (Some(None), _) => "its source has something newer",
                    (None, check::State::Current | check::State::New(_)) => "up to date",
                    (None, check::State::Fixed) => "from one fixed revision",
                    (None, check::State::Failed(_)) => "its source did not answer",
                    (None, check::State::Unknown) => "not checked yet",
                };
                format!("only for you, {words}")
            }
            Standing::Free if self.version.is_some() => format!("in your system{later}"),
            Standing::Free => String::new(),
        }
    }

    /// Its line in another way, if it has one, together with the licence that has to be allowed for that.
    pub fn changed(&self, change: impl FnOnce(&mut Line)) -> Option<Wish> {
        let Standing::Listed { mut line, .. } = self.standing.clone() else { return None };
        change(&mut line);
        let allow = self.found.as_ref().filter(|_| !self.is_allowed && line.is_on);
        let allow = allow.map(|found| found.entry().name.to_string());
        Some(Wish { line: Some(line), allow })
    }

    /// A line for something new.
    pub fn added(&self, line: Line) -> Wish {
        let entry = self.found.as_ref().map(Found::entry);
        let allow = entry.filter(|_| !self.is_allowed).map(|entry| entry.name.to_string());
        Wish { line: Some(line), allow }
    }
}

/// What can be done with a program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Add,
    AddAnyway,
    /// Into a list, although it is in the profile already.
    AddAsWell,
    Allow,
    Keep,
    On,
    Off,
    Remove,
    Update,
    /// For this user, at once and without the configuration.
    Install,
    /// The same, where the configuration has a list as well.
    Alone,
    Uninstall,
    SetUp,
}

impl Act {
    /// What it is called, and what it does.
    pub fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Add => ("Install", "Writes it into your configuration. It is there after the next rebuild"),
            Self::AddAnyway => ("Install anyway", "Writes it into your configuration all the same"),
            Self::AddAsWell => {
                ("Into your configuration", "It is there for every user after the next rebuild")
            }
            Self::Allow => ("Allow its licence", "Writes that into the list, for this program only"),
            Self::Keep => ("Keep it", "It stays as it is in your system"),
            Self::On => ("Switch on", "It is there after the next rebuild"),
            Self::Off => ("Switch off", "Its line stays in your configuration, and the program goes"),
            Self::Remove => ("Remove", "Takes it out of your configuration with the next rebuild"),
            Self::Update => ("Update", "Brings this program to its newest version"),
            Self::Install => ("Install", "Installs it at once, for your user and without the configuration"),
            Self::Alone => {
                ("Only for you", "Installs it at once, for your user and without the configuration")
            }
            Self::Uninstall => ("Remove", "Removes it at once. Your files and its settings stay"),
            Self::SetUp => ("Into your configuration", "Shows what is missing for that"),
        }
    }

    /// Something that most people come for. Taking away what is there is never that.
    pub fn is_best(self) -> bool {
        matches!(self, Self::Add | Self::Allow | Self::Keep | Self::Update | Self::Install)
    }

    /// These start a job, and there is only one at a time.
    pub fn is_job(self) -> bool {
        matches!(self, Self::Update | Self::Install | Self::Alone | Self::Uninstall)
    }

    /// For something that Nix does not build, they would do nothing.
    pub fn needs_it(self) -> bool {
        matches!(self, Self::Add | Self::AddAnyway | Self::Install | Self::Alone)
    }
}

impl Subject {
    /// Everything that makes sense for a program, best first.
    pub fn acts(&self, details: Option<&Details>, has_lists: bool) -> Vec<Act> {
        let is_blocked = self.is_blocked();
        match &self.standing {
            Standing::Listed { line, .. } => {
                let is_refused = !self.is_allowed && !is_blocked;
                let turn = if line.is_on { Act::Off } else { Act::On };
                let allow = is_refused.then_some(Act::Allow);
                allow.into_iter().chain([turn, Act::Remove]).collect()
            }
            Standing::Leaving(_) => vec![Act::Keep],
            Standing::Mine { news, .. } => {
                let can_add = has_lists && !self.is_twice && !is_blocked;
                let update = news.is_some().then_some(Act::Update);
                let add = can_add.then_some(Act::AddAsWell);
                update.into_iter().chain([Act::Uninstall]).chain(add).collect()
            }
            Standing::Free if has_lists => {
                let add = if self.is_sensible(details) { Act::Add } else { Act::AddAnyway };
                vec![add, Act::Alone]
            }
            Standing::Free => vec![Act::Install, Act::SetUp],
        }
    }
}

/// Something that somebody should know before anything else, in a few words and perhaps with a line to copy.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Warning {
    pub text: String,
    /// What to do about it.
    pub advice: &'static str,
    pub line: Option<String>,
    pub is_bad: bool,
}

impl Warning {
    fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Self::default() }
    }

    fn bad(text: impl Into<String>) -> Self {
        Self { is_bad: true, ..Self::new(text) }
    }
}

impl Subject {
    /// What somebody should know about it here.
    pub fn warnings(&self, details: Option<&Details>) -> Vec<Warning> {
        let mut warnings = Vec::new();
        if self.is_twice {
            let text =
                "It is in your configuration and once more only for you. The one only for you is used.";
            warnings.push(Warning::new(text));
        }
        let Some(entry) = self.found.as_ref().map(Found::entry) else { return warnings };
        if let Some(details) = details {
            let bad = details.holes.iter().map(|hole| Warning::bad(format!("Known security hole: {hole}")));
            warnings.extend(bad);
            warnings.extend(details.problems.iter().map(Warning::new));
        }
        if entry.is_blocked && details.is_some_and(|details| details.holes.is_empty()) {
            let is_on = matches!(&self.standing, Standing::Listed { line, .. } if line.is_on);
            let advice =
                if is_on { "Switch it off before you update, or the update stops there." } else { "" };
            let text = "It is marked as broken, so Nix does not build it.";
            warnings.push(Warning { advice, ..Warning::bad(text) });
        }
        let is_new = matches!(self.standing, Standing::Free | Standing::Mine { .. });
        if !self.is_allowed && !entry.is_blocked && is_new {
            warnings.push(Warning::new("It is not free software. Adding it allows that for this program."));
        }
        let cautions = details.map(|details| details.cautions(&entry)).unwrap_or_default();
        warnings.extend(cautions.iter().filter_map(|caution| {
            let warning = Warning::new(advice(caution)?);
            Some(Warning { line: caution.line(entry.attribute), ..warning })
        }));
        warnings
    }

    /// The line that lets NixOS set it up, if it can do that.
    pub fn module(&self, details: Option<&Details>) -> Option<String> {
        let (entry, details) = self.found.as_ref().map(Found::entry).zip(details)?;
        let cautions = details.cautions(&entry);
        cautions.iter().find(|one| matches!(one, Caution::Module(_)))?.line(entry.attribute)
    }

    /// Whether a list can hold this module in place of the package.
    pub fn has_module(&self, details: Option<&Details>) -> bool {
        let is_module = matches!(&self.standing, Standing::Listed { line, .. } if line.form == Form::Module);
        let own = format!("programs.{}.enable = true;", self.name);
        is_module || modules::is_needed(&self.name) || self.module(details) == Some(own)
    }

    /// Whether adding it does what somebody hopes for.
    pub fn is_sensible(&self, details: Option<&Details>) -> bool {
        let known = self.found.as_ref().map(Found::entry).zip(details);
        let is_useless = |caution: &Caution| matches!(caution, Caution::NoEffect(_));
        !known.is_some_and(|(entry, details)| details.cautions(&entry).iter().any(is_useless))
    }
}

/// Why it does nothing in a list. A module is no reason, but another way.
fn advice(caution: &Caution) -> Option<&'static str> {
    Some(match caution {
        Caution::Module(_) => return None,
        Caution::NoEffect(Part::Library) => {
            "It is a library. Other packages bring their own, so it does nothing in a list."
        }
        Caution::NoEffect(Part::Plugin) => {
            "It is a part of another program and does nothing on its own. Its program has to be told about it."
        }
        Caution::NoEffect(Part::Kernel) => "It belongs to the kernel, so a list does nothing for it.",
        Caution::NoEffect(Part::Font) => "Programs do not find a font in a list. Write this instead:",
    })
}

/// All categories that there are, and how many programs each of them has.
pub fn categories(lists: &Lists, wanted: &Wanted) -> BTreeMap<String, usize> {
    let mut categories: BTreeMap<String, usize> = BTreeMap::new();
    // Also those with nothing in them.
    categories.extend(lists.files.iter().flat_map(|list| &list.categories).map(|name| (name.clone(), 0)));
    let wishes = wanted.programs.values().filter_map(|wish| wish.line.as_ref());
    for line in lists.programs.iter().map(|program| &program.line).chain(wishes) {
        *categories.entry(line.category.clone()).or_default() += 1;
    }
    categories.remove("");
    categories
}

/// What somebody has chosen for the next new program.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Next {
    pub category: Option<String>,
    pub list: Option<String>,
    /// How the program with this name would be written down.
    pub form: Option<(String, Form)>,
}

/// Where something new goes: where the last one went, or where most programs are.
pub fn proposal(lists: Option<&Lists>, wanted: &Wanted, next: &Next, name: &str) -> Line {
    let files = lists.map(|lists| lists.files.as_slice()).unwrap_or_default();
    let is_there = |name: &&String| files.iter().any(|list| list.name == **name);
    let usable = files.iter().rev().find(|list| list.problem.is_none()).or(files.last());
    let list = next.list.as_ref().filter(is_there).cloned();
    let form = next.form.as_ref().filter(|(program, _)| program == name);
    let usual = || if modules::is_needed(name) { Form::Module } else { Form::default() };
    let largest = || categories(lists?, wanted).into_iter().max_by_key(|(_, count)| *count);
    Line {
        list: list.or(usable.map(|list| list.name.clone())).unwrap_or_default(),
        category: next.category.clone().or(largest().map(|(name, _)| name)).unwrap_or_else(|| FIRST.into()),
        is_on: true,
        form: form.map_or_else(usual, |(_, form)| form.clone()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::engine::index::Index;

    /// A package of the index with this mark, such as `u` for one that is not free.
    fn subject(mark: &str, standing: Standing) -> Subject {
        let index = Index::parse(format!("nix-manager packages 1\tabc\nmpv\tmpv\t2.0\t{mark}\t\tA player\n"));
        let found = Arc::new(index.unwrap()).find("mpv").remove(0);
        Subject {
            name: "mpv".into(),
            found: Some(found),
            standing,
            version: None,
            is_unknown: false,
            is_allowed: mark.is_empty(),
            is_twice: false,
            look: None,
        }
    }

    fn listed(is_on: bool, state: State) -> Standing {
        Standing::Listed {
            line: Line {
                list: "programs.nix".into(),
                category: "Media".into(),
                is_on,
                form: Form::default(),
            },
            state,
        }
    }

    fn mine(news: Option<Option<&str>>) -> Standing {
        let news = news.map(|next| next.map(str::to_string));
        Standing::Mine { entry: Box::default(), news, source: check::State::Current }
    }

    #[test]
    fn where_it_stands() {
        let says = |standing: Standing, version: Option<&str>| {
            let subject = Subject { version: version.map(str::to_string), ..subject("", standing) };
            [subject.version(None), subject.state()].join(", ")
        };
        let is = [
            says(listed(true, State::Built), Some("1.0")),
            says(listed(true, State::Built), Some("2.0")),
            says(listed(true, State::NotBuilt), None),
            says(listed(false, State::Built), None),
            says(listed(true, State::Unknown), None),
            says(listed(true, State::Unknown), Some("2.0")),
            says(listed(false, State::NotBuilt), Some("1.0")),
            says(mine(Some(Some("2.0"))), Some("1.0")),
            says(mine(Some(None)), Some("1.0")),
            says(mine(None), Some("1.0")),
            says(Standing::Free, Some("1.0")),
            says(Standing::Free, None),
        ];
        let should_be = [
            "1.0, in your system, 2.0 after an update",
            "2.0, in your system",
            "2.0, comes with the next rebuild",
            "2.0, switched off",
            "2.0, in your configuration",
            "2.0, in your system",
            "1.0, off after the next rebuild",
            "1.0 → 2.0, only for you",
            "1.0, only for you, its source has something newer",
            "1.0, only for you, up to date",
            "1.0, in your system, 2.0 after an update",
            "2.0, ",
        ];
        assert_eq!(is, should_be);
    }

    #[test]
    fn what_can_be_done() {
        let acts = |mark, standing, has_lists| subject(mark, standing).acts(None, has_lists);
        assert_eq!(acts("", listed(true, State::Built), true), [Act::Off, Act::Remove]);
        assert_eq!(acts("", listed(false, State::Built), true), [Act::On, Act::Remove]);
        assert_eq!(acts("u", listed(true, State::Built), true), [Act::Allow, Act::Off, Act::Remove]);
        assert_eq!(acts("b", listed(true, State::Built), true), [Act::Off, Act::Remove]);
        assert_eq!(acts("", mine(Some(None)), true), [Act::Update, Act::Uninstall, Act::AddAsWell]);
        assert_eq!(acts("", mine(None), false), [Act::Uninstall]);
        assert_eq!(acts("", Standing::Free, true), [Act::Add, Act::Alone]);
        assert_eq!(acts("", Standing::Free, false), [Act::Install, Act::SetUp]);
    }
}
