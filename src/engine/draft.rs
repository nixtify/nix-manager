//! What somebody has chosen and not built yet: switches of the system, and programs for the lists. It is on the disk, so
//! that it is still there after the window was closed. Nothing of it is in the configuration before a build.

use std::{
    collections::{BTreeMap, BTreeSet},
    iter,
    path::PathBuf,
};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{
    lists::{Action, Change, Line, Lists},
    place::{self, Place},
    switches::{Switches, Values},
};
use crate::paths;

/// Nobody goes back further than this.
const STEPS: usize = 100;

static NOTHING: Wanted = Wanted { switches: BTreeMap::new(), programs: BTreeMap::new() };

/// Every step that somebody took, to take the last one back.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    /// The configuration that it is for.
    folder: PathBuf,
    /// What was wanted after each step.
    steps: Vec<Wanted>,
}

/// Only what is different from the configuration.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Wanted {
    pub switches: Values,
    /// By the name that stands in a list.
    pub programs: BTreeMap<String, Wish>,
}

/// How a program has to stand in the lists.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wish {
    /// The line that counts. `None` takes the program out of all lists.
    pub line: Option<Line>,
    /// The name that allows a licence that is not free.
    pub allow: Option<String>,
}

impl Draft {
    /// What was not built the last time.
    pub fn recall(place: &Place) -> Self {
        let known: Option<Self> = place::recall(&file());
        let is_ours = |draft: &Self| draft.folder == place.folder;
        known.filter(is_ours).unwrap_or(Self { folder: place.folder.clone(), steps: Vec::new() })
    }

    pub fn remember(&self) -> Result<()> {
        place::remember(&file(), self)
    }

    pub fn now(&self) -> &Wanted {
        self.steps.last().unwrap_or(&NOTHING)
    }

    /// What was wanted before the last step.
    pub fn before(&self) -> &Wanted {
        self.steps.iter().nth_back(1).unwrap_or(&NOTHING)
    }

    /// Takes one step.
    pub fn change(&mut self, change: impl FnOnce(&mut Wanted)) {
        let mut wanted = self.now().clone();
        change(&mut wanted);
        if self.steps.len() == STEPS {
            self.steps.remove(0);
        }
        self.steps.push(wanted);
    }

    /// Takes the last step back.
    pub fn undo(&mut self) {
        self.steps.pop();
    }

    /// Forgets what the configuration says by now, and switches that are in no file any more. Without lists, or with one
    /// that nobody can read, the programs wait, and so do unknown switches.
    pub fn settle(&mut self, switches: &Switches, lists: Option<&Lists>) {
        let lists = lists.filter(|lists| lists.files.iter().all(|list| list.problem.is_none()));
        for wanted in &mut self.steps {
            wanted.switches.retain(|key, value| match switches.get(key) {
                Some(switch) => switch.value != *value,
                None => !switches.is_complete(),
            });
            if let Some(lists) = lists {
                wanted.programs.retain(|name, wish| !wish.changes(name, lists).is_empty());
            }
        }
        self.steps.dedup();
        if *self.now() == NOTHING {
            self.steps.clear();
        }
    }
}

fn file() -> PathBuf {
    paths::state_dir().join("draft.json")
}

impl Wanted {
    pub fn count(&self) -> usize {
        self.switches.len() + self.programs.len()
    }

    /// Remembers how a program has to stand in a list. Without a line, it goes.
    pub fn wish(&mut self, name: &str, wish: Wish) {
        // A licence that was agreed to before stays so.
        let before = self.programs.get(name).and_then(|before| before.allow.clone());
        let allow = wish.allow.or(before).filter(|_| wish.line.is_some());
        self.programs.insert(name.into(), Wish { allow, ..wish });
    }

    /// What has to be written into the lists.
    pub fn changes(&self, lists: &Lists) -> Vec<Change> {
        self.programs.iter().flat_map(|(name, wish)| wish.changes(name, lists)).collect()
    }
}

impl Wish {
    fn changes(&self, name: &str, lists: &Lists) -> Vec<Change> {
        let change = |list: &str, action| Change { list: list.into(), name: name.into(), action };
        let known = lists.programs.iter().find(|program| program.name == name);
        let lines = || known.into_iter().flat_map(|program| iter::once(&program.line).chain(&program.others));
        let Some(wanted) = &self.line else {
            let files: BTreeSet<&str> = lines().map(|line| line.list.as_str()).collect();
            return files.into_iter().map(|list| change(list, Action::Remove)).collect();
        };
        let mut changes = Vec::new();
        if let Some(program) = known.filter(|program| program.line.list != wanted.list) {
            changes.push(change(&program.line.list, Action::Remove));
        }
        let (category, is_on, form) = (wanted.category.clone(), wanted.is_on, wanted.form.clone());
        match lines().find(|line| line.list == wanted.list) {
            None => changes.push(change(&wanted.list, Action::Add { category, is_on, form })),
            Some(line) => {
                if line.category != category {
                    changes.push(change(&wanted.list, Action::Move { category }));
                }
                if line.form != form {
                    changes.push(change(&wanted.list, Action::Turn(form)));
                }
                if line.is_on != is_on {
                    changes.push(change(&wanted.list, Action::Switch(is_on)));
                }
            }
        }
        // One line that is on is enough, so a program is only off if it is off everywhere.
        let gone = known.map(|program| &program.line.list);
        let other = lines().filter(|line| line.is_on && !is_on && line.list != wanted.list);
        let other: BTreeSet<&String> =
            other.map(|line| &line.list).filter(|list| Some(*list) != gone).collect();
        changes.extend(other.into_iter().map(|list| change(list, Action::Switch(false))));
        if let Some(allow) = self.allow.as_ref().filter(|name| !lists.allows_name(name)) {
            changes.push(Change { list: wanted.list.clone(), name: allow.clone(), action: Action::Allow });
        }
        changes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{
        explain::Problem,
        lists::{Form, List, Program, Release, State},
        switches::{File, Switch, Value},
    };

    const SHARED: &str = "programs.nix";
    const OWN: &str = "desk/programs.nix";

    fn line(list: &str, category: &str, is_on: bool) -> Line {
        Line { list: list.into(), category: category.into(), is_on, form: Form::default() }
    }

    fn lists() -> Lists {
        let list = |name: &str| List { name: name.into(), ..List::default() };
        let program = |name: &str, line: Line, others: Vec<Line>| Program {
            name: name.into(),
            line,
            others,
            state: State::Built,
        };
        let mut lists = Lists::default();
        lists.files = vec![list(SHARED), list(OWN)];
        lists.programs = vec![
            program("mpv", line(SHARED, "Media", true), Vec::new()),
            program("vlc", line(OWN, "Media", false), vec![line(SHARED, "Media", false)]),
            program("both", line(SHARED, "", true), vec![line(OWN, "", true)]),
        ];
        lists
    }

    fn changes(name: &str, line: Option<Line>, allow: Option<&str>) -> Vec<(String, Action)> {
        let wish = Wish { line, allow: allow.map(str::to_string) };
        wish.changes(name, &lists()).into_iter().map(|one| (one.list, one.action)).collect()
    }

    #[test]
    fn what_has_to_be_written() {
        let form = Form::default;
        let add = |category: &str| Action::Add { category: category.into(), is_on: true, form: form() };
        let to = |category: &str| Action::Move { category: category.into() };
        let (own, shared) = (OWN.to_string(), SHARED.to_string());
        assert_eq!(changes("mpv", Some(line(SHARED, "Media", true)), None), []);
        assert_eq!(changes("new", None, None), []);
        assert_eq!(
            changes("mpv", Some(line(SHARED, "Players", false)), None),
            [(shared.clone(), to("Players")), (shared.clone(), Action::Switch(false))]
        );
        let stable = Form::Package(Some(Release::Stable));
        assert_eq!(
            changes("mpv", Some(Line { form: stable.clone(), ..line(SHARED, "Media", true) }), None),
            [(shared.clone(), Action::Turn(stable))]
        );
        assert_eq!(
            changes("both", Some(line(SHARED, "", false)), None),
            [(shared.clone(), Action::Switch(false)), (own.clone(), Action::Switch(false))]
        );
        assert_eq!(
            changes("mpv", Some(line(OWN, "Media", true)), None),
            [(shared.clone(), Action::Remove), (own.clone(), add("Media"))]
        );
        // A line of the other list is used again.
        assert_eq!(
            changes("vlc", Some(line(SHARED, "Media", true)), None),
            [(own.clone(), Action::Remove), (shared.clone(), Action::Switch(true))]
        );
        assert_eq!(changes("vlc", None, None), [(own.clone(), Action::Remove), (shared, Action::Remove)]);
        assert_eq!(
            changes("obsidian", Some(line(OWN, "Work", true)), Some("obsidian")),
            [(own.clone(), add("Work")), (own, Action::Allow)]
        );
    }

    #[test]
    fn steps() {
        let place = Place { folder: "/etc/nixos".into(), host: "desk".into() };
        let mut draft = Draft { folder: place.folder, ..Draft::default() };
        let want = |name: &str, line: Option<Line>| {
            let (name, wish) = (name.to_string(), Wish { line, allow: None });
            move |wanted: &mut Wanted| drop(wanted.programs.insert(name, wish))
        };
        draft.change(want("mpv", None));
        draft.change(|wanted| drop(wanted.switches.insert("a.b".into(), Value::Switch(true))));
        draft.change(want("new", Some(line(OWN, "Work", true))));
        assert_eq!((draft.now().count(), draft.now().changes(&lists()).len()), (3, 2));
        assert_eq!(draft.before().count(), 2);
        draft.undo();
        assert_eq!((draft.now().count(), draft.now().programs.contains_key("new")), (2, false));

        // The switch is built, and with it the step that was only about it.
        let switch = Switch {
            key: "a.b".into(),
            file: "switches.nix".into(),
            category: String::new(),
            value: Value::Switch(true),
            about: String::new(),
            choices: Vec::new(),
        };
        let file = File { name: "switches.nix".into(), problem: None };
        let mut switches = Switches { files: vec![file], list: vec![switch], ..Switches::default() };
        draft.settle(&switches, Some(&lists()));
        assert_eq!((draft.steps.len(), draft.now().count()), (1, 1));
        // Nobody knows what stands in a list that cannot be read.
        let mut broken = lists();
        broken.programs.clear();
        broken.files[0].problem = Some(Problem::new("Broken", ""));
        draft.settle(&switches, Some(&broken));
        draft.settle(&switches, None);
        assert_eq!(draft.now().count(), 1);

        draft.change(want("mpv", Some(line(SHARED, "Media", true))));
        draft.settle(&switches, Some(&lists()));
        assert!(draft.steps.is_empty());
        draft.undo();
        assert_eq!(*draft.now(), NOTHING);
        let text = serde_json::to_string(&draft).unwrap();
        assert_eq!(serde_json::from_str::<Draft>(&text).unwrap(), draft);

        // Nobody can build a switch that is in no file, but a file with a mistake can still have it.
        draft.change(|wanted| drop(wanted.switches.insert("a.c".into(), Value::Switch(true))));
        switches.files[0].problem = Some(Problem::new("Broken", ""));
        draft.settle(&switches, None);
        assert_eq!(draft.now().count(), 1);
        switches.files[0].problem = None;
        draft.settle(&switches, None);
        assert_eq!(*draft.now(), NOTHING);
    }
}
