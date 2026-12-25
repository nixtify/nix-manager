//! The program that is chosen: what it is and where it stands, as far as that is known without asking anybody.

use std::collections::BTreeMap;

use super::{
    super::App,
    facts::{Facts, Here, Package, Question},
    item::{self, Key, is_nixpkgs, version},
    known::Knowledge,
};
use crate::engine::{
    check,
    details::{Caution, Part},
    draft::Wish,
    generations,
    index::Found,
    listfile::plain_name,
    lists::{self, Home, Line, Lists, State},
    profiles::Entry,
    store::split_name,
};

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
    pub question: Question,
    /// The list of packages is there, and has nothing with this name.
    pub is_unknown: bool,
    /// Whether NixOS would install it, as far as its licence goes.
    pub is_allowed: bool,
    /// The other place that has it as well.
    pub is_twice: bool,
}

impl Subject {
    pub fn new(app: &App, key: &Key, known: &Knowledge) -> Self {
        let (data, choices, slow) = (app.data.borrow(), app.choices.borrow(), app.slow.borrow());
        let lists = data.home.lists();
        let found = item::package(key, &data.programs).and_then(|name| known.about(&name));
        let (name, standing) = match key {
            Key::Package(name) => {
                (name.clone(), standing(lists, name, choices.draft.now().programs.get(name)))
            }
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
        let in_system = slow.installed.as_ref().zip(entry.as_ref());
        let in_system = in_system.and_then(|(installed, entry)| version(installed, entry.name));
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
        let here = match (&standing, &entry) {
            (Standing::Mine { entry, .. }, _) => {
                entry.paths.first().map(|path| Here { root: path.clone(), name: split_name(path).0.into() })
            }
            (_, Some(entry)) if in_system.is_some() => {
                Some(Here { root: generations::RUNNING.into(), name: entry.name.into() })
            }
            _ => None,
        };
        Self {
            question: Question {
                package: entry.as_ref().map(|entry| Package {
                    channel: app.channel(),
                    attribute: entry.attribute.into(),
                    is_free: entry.is_free,
                }),
                here,
            },
            is_allowed: entry
                .as_ref()
                .is_none_or(|entry| lists.map_or(entry.is_free, |lists| lists.allows(entry))),
            version: match &standing {
                Standing::Mine { entry, .. } => Some(entry.version.clone()),
                _ => in_system,
            },
            is_unknown: found.is_none() && known.now().index.is_some(),
            name,
            found: found.clone(),
            standing,
            is_twice,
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
        (None, Some(program)) => {
            Standing::Listed { line: program.line.clone(), state: program.state.clone() }
        }
        (None, None) => Standing::Free,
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
    pub fn warnings(&self, facts: &Facts) -> Vec<Warning> {
        let mut warnings = Vec::new();
        let left_out = match &self.standing {
            Standing::Listed { state: State::LeftOut(reason), .. } => Some(reason),
            _ => None,
        };
        if let Some(reason) = left_out {
            let text = format!("Left out of your system, because it {reason}.");
            warnings.push(Warning { advice: lists::way_on(reason), ..Warning::bad(text) });
        }
        if self.is_twice {
            let text =
                "It is in your configuration and once more only for you. The one only for you is used.";
            warnings.push(Warning::new(text));
        }
        let Some(entry) = self.found.as_ref().map(Found::entry) else { return warnings };
        let details = facts.details.known();
        if let Some(details) = details {
            let bad = details.holes.iter().map(|hole| Warning::bad(format!("Known security hole: {hole}")));
            warnings.extend(bad);
            warnings.extend(details.problems.iter().map(Warning::new));
        }
        if left_out.is_none() && entry.is_blocked && details.is_some_and(|details| details.holes.is_empty()) {
            warnings.push(Warning::bad("It is marked as broken, so Nix does not build it."));
        }
        let is_new = matches!(self.standing, Standing::Free | Standing::Mine { .. });
        if !self.is_allowed && !entry.is_blocked && is_new {
            warnings.push(Warning::new("It is not free software. Adding it allows that for this program."));
        }
        let cautions = details.map(|details| details.cautions(&entry)).unwrap_or_default();
        warnings.extend(
            cautions.iter().map(|caution| Warning {
                line: caution.line(entry.attribute),
                ..Warning::new(advice(caution))
            }),
        );
        warnings
    }

    /// Whether adding it does what somebody hopes for.
    pub fn is_sensible(&self, facts: &Facts) -> bool {
        let entry = self.found.as_ref().map(Found::entry);
        let details = facts.details.known();
        !entry.zip(details).is_some_and(|(entry, details)| !details.cautions(&entry).is_empty())
    }
}

fn advice(caution: &Caution) -> &'static str {
    match caution {
        Caution::Module(_) => {
            "NixOS can set it up, which does more than adding the package. Write this instead:"
        }
        Caution::NoEffect(Part::Library) => {
            "It is a library. Other packages bring their own, so it does nothing in a list."
        }
        Caution::NoEffect(Part::Plugin) => {
            "It is a part of another program and does nothing on its own. Its program has to be told about it."
        }
        Caution::NoEffect(Part::Kernel) => "It belongs to the kernel, so a list does nothing for it.",
        Caution::NoEffect(Part::Font) => "Programs do not find a font in a list. Write this instead:",
    }
}

/// All categories that there are, and how many programs each of them has.
pub fn categories(app: &App) -> BTreeMap<String, usize> {
    let (data, choices) = (app.data.borrow(), app.choices.borrow());
    let Home::Lists(lists) = &data.home else { return BTreeMap::new() };
    let mut categories: BTreeMap<String, usize> = BTreeMap::new();
    // Also those with nothing in them.
    categories.extend(lists.files.iter().flat_map(|list| &list.categories).map(|name| (name.clone(), 0)));
    let wishes = choices.draft.now().programs.values().filter_map(|wish| wish.line.as_ref());
    for line in lists.programs.iter().map(|program| &program.line).chain(wishes) {
        *categories.entry(line.category.clone()).or_default() += 1;
    }
    categories.remove("");
    categories
}
