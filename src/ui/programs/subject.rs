//! The program that is chosen: what it is and where it stands, as far as that is known without asking anybody.

use std::{collections::BTreeMap, rc::Rc};

use super::{
    super::App,
    facts::{Facts, Here, Package, Question},
    known::Knowledge,
};
use crate::engine::{
    check,
    details::{Caution, Part},
    draft::Wish,
    generations,
    index::Found,
    listfile::plain_name,
    lists::{Form, Home, Line, Lists, State},
    modules,
    pictures::Look,
    profiles::Entry,
    store::split_name,
    weight::Weight,
};
use crate::view::programs::{self, Key, is_nixpkgs, version};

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
    /// Its icon and screenshots, if there are any.
    pub look: Option<Look>,
}

impl Subject {
    pub fn new(app: &App, key: &Key, known: &Knowledge) -> Self {
        let (data, choices, slow) = (app.data.borrow(), app.choices.borrow(), app.slow.borrow());
        let lists = data.home.lists();
        let found = programs::package(key, &data.programs).and_then(|name| known.about(&name));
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
            look: found.as_ref().and_then(|found| known.now().look(found).cloned()),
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
        (None, Some(program)) => Standing::Listed { line: program.line.clone(), state: program.state },
        (None, None) => Standing::Free,
    }
}

impl Subject {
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

    /// Writes its line in another way, and says whether it has one.
    pub fn change(&self, app: &Rc<App>, change: impl FnOnce(&mut Line)) -> bool {
        let Standing::Listed { mut line, .. } = self.standing.clone() else { return false };
        change(&mut line);
        let allow = self.found.as_ref().filter(|_| !self.is_allowed && line.is_on);
        app.wish(&self.name, Some(line), allow.map(|found| found.entry().name.to_string()));
        true
    }
}

impl App {
    /// Remembers what somebody wants to have in a list until it is built. Without a line, the program goes.
    pub(super) fn wish(self: &Rc<Self>, name: &str, line: Option<Line>, allow: Option<String>) {
        self.want(|wanted| {
            // A licence that was agreed to before stays so.
            let before = wanted.programs.get(name).and_then(|wish| wish.allow.clone());
            let allow = allow.or(before).filter(|_| line.is_some());
            wanted.programs.insert(name.into(), Wish { line, allow });
        });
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
    pub fn module(&self, facts: &Facts) -> Option<String> {
        let (entry, details) = self.found.as_ref().map(Found::entry).zip(facts.details.known())?;
        let cautions = details.cautions(&entry);
        cautions.iter().find(|one| matches!(one, Caution::Module(_)))?.line(entry.attribute)
    }

    /// Whether a list can hold this module in place of the package.
    pub fn has_module(&self, facts: &Facts) -> bool {
        let is_module = matches!(&self.standing, Standing::Listed { line, .. } if line.form == Form::Module);
        let own = format!("programs.{}.enable = true;", self.name);
        is_module || modules::is_needed(&self.name) || self.module(facts) == Some(own)
    }

    /// Whether adding it does what somebody hopes for.
    pub fn is_sensible(&self, facts: &Facts) -> bool {
        let known = self.found.as_ref().map(Found::entry).zip(facts.details.known());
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

#[cfg(test)]
pub mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::engine::index::Index;

    /// A package of the index with this mark, such as `u` for one that is not free.
    pub fn subject(mark: &str, standing: Standing) -> Subject {
        let index = Index::parse(format!("nix-manager packages 1\tabc\nmpv\tmpv\t2.0\t{mark}\t\tA player\n"));
        let found = Arc::new(index.unwrap()).find("mpv").remove(0);
        Subject {
            name: "mpv".into(),
            found: Some(found),
            standing,
            version: None,
            question: Question { package: None, here: None },
            is_unknown: false,
            is_allowed: mark.is_empty(),
            is_twice: false,
            look: None,
        }
    }

    pub fn listed(is_on: bool, state: State) -> Standing {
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

    pub fn mine(news: Option<Option<&str>>) -> Standing {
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
}
