//! The module about the configuration: where it is, whether something in it waits for somebody, and in the console its
//! last commits.

use std::rc::Rc;

use gtk::{pango::EllipsizeMode, prelude::*};

use super::{
    super::{
        App,
        data::Data,
        mosaic::Rows,
        page::Page,
        widgets::{Slot, column, label, line, px, separator, whole_on_hover},
        words,
    },
    Need,
    module::{Headline, Module, data, ends, is_console},
};
use crate::{engine::pull::Remote, paths};

/// So many lines about the state of the folder, or the commits would have no room.
const LINES: usize = 3;
/// So many commits have room in any case, also before they are known.
const COMMITS: usize = 3;

/// What the module says.
#[derive(Debug, PartialEq)]
enum Story {
    /// In two lines: there is no configuration.
    Nothing(&'static str, &'static str),
    Folder {
        path: String,
        branch: String,
        lines: Vec<(&'static str, String)>,
        /// Revision, title and age, the newest first.
        commits: Vec<[String; 3]>,
    },
}

pub struct Configuration {
    pub module: Module,
    story: Slot<Story>,
}

impl Configuration {
    pub fn new(app: &Rc<App>) -> Self {
        let opening = Rc::clone(app);
        let module = Module::new("Configuration", move || {
            let page = leads_to(&opening.data.borrow());
            opening.go(page);
        });
        let story = Slot::new();
        story.place.set_vexpand(true);
        module.add(&story.place);
        // Without frames, the room that is left belongs to the logo.
        module.widget.set_vexpand(is_console());
        Self { module, story }
    }

    pub fn update(&self, app: &App, first: Option<Need>) {
        let known = app.data.borrow();
        self.module.set_marked(first == Some(Need::Configuration));
        let host = known.place.as_ref().map(|place| place.host.as_str()).unwrap_or_default();
        let story = story(&known, is_console());
        let sum = match &story {
            Story::Nothing(large, detail) => format!("{large}, {detail}"),
            Story::Folder { path, lines, .. } => {
                let lines = lines.iter().map(|(name, value)| format!("{name}: {value}"));
                std::iter::once(path.clone()).chain(lines).collect::<Vec<_>>().join(", ")
            }
        };
        self.module.show(host, &sum);
        self.story.show(story, write);
    }
}

/// The page that has to do with what the module says first.
fn leads_to(known: &Data) -> Page {
    let is_behind = known.remote.as_ref().is_some_and(|remote| !remote.waiting.is_empty());
    match () {
        () if known.place.is_none() => Page::Settings,
        () if is_behind => Page::Updates,
        () if known.catalog.is_some() => Page::System,
        () => Page::Settings,
    }
}

fn story(known: &Data, has_commits: bool) -> Story {
    let Some(place) = &known.place else {
        return if known.is_loaded {
            Story::Nothing("Not found", "Choose the folder with your flake.nix")
        } else {
            reading(has_commits)
        };
    };
    let recent = known.remote.as_ref().map(|remote| &remote.recent[..]).unwrap_or_default();
    let commits = recent.iter().map(|one| [one.id.clone(), one.title.clone(), words::ago(one.time)]);
    Story::Folder {
        path: paths::display(&place.folder),
        branch: known.remote.as_ref().map_or("not a Git folder".into(), |remote| remote.branch.clone()),
        lines: lines(known, !has_commits),
        commits: commits.filter(|_| has_commits).collect(),
    }
}

/// Nothing is known yet, but it has the room that it will most likely need.
fn reading(has_commits: bool) -> Story {
    let names: &[&str] =
        if has_commits { &["Changes", "Nixpkgs"] } else { &["Changes", "Commit", "Nixpkgs"] };
    Story::Folder {
        path: "Reading".into(),
        branch: String::new(),
        lines: names.iter().map(|name| (*name, String::new())).collect(),
        commits: vec![Default::default(); if has_commits { COMMITS } else { 0 }],
    }
}

/// What waits for somebody comes first, and what is only good to know fills the rest.
fn lines(known: &Data, has_last_commit: bool) -> Vec<(&'static str, String)> {
    let (mut waiting, mut calm) = (Vec::new(), Vec::new());
    let pending = known.pending().count();
    if pending > 0 {
        waiting.push(("Switches", format!("{pending} not in use yet")));
    }
    if let Some(Remote { ahead, waiting: new, changed, recent, .. }) = &known.remote {
        if let Some(newest) = new.first() {
            let count = words::count(new.len(), "new commit");
            waiting.push(("Server", format!("{count}, {}", words::ago(newest.time))));
        }
        if *ahead > 0 {
            waiting.push(("Server", format!("{} not there yet", words::count(*ahead, "commit"))));
        }
        if *changed > 0 {
            waiting.push(("Changes", format!("{} in no commit", words::count(*changed, "file"))));
        } else {
            calm.push(("Changes", "none".into()));
        }
        if let Some(last) = recent.first().filter(|_| has_last_commit) {
            calm.push(("Commit", format!("{}, {}", words::ago(last.time), last.title)));
        }
    }
    let nixpkgs = known.inputs.iter().find(|input| input.origin.is_nixpkgs() && input.modified > 0);
    calm.extend(nixpkgs.map(|input| ("Nixpkgs", words::age(input.modified))));
    waiting.append(&mut calm);
    waiting.truncate(LINES);
    waiting
}

fn write(place: &gtk::Box, story: &Story) {
    let (path, branch, lines, commits) = match story {
        Story::Nothing(large, detail) => {
            let headline = Headline::new();
            headline.show(large, "");
            place.append(&headline.widget);
            place.append(&data(detail));
            return;
        }
        Story::Folder { path, branch, lines, commits } => (path, branch, lines, commits),
    };
    let folder = label(path, &[if is_console() { "mono" } else { "heading" }]);
    folder.set_ellipsize(EllipsizeMode::Start);
    place.append(&ends(&folder, &data(branch)));
    let rest = column(8.0);
    rest.set_margin_top(px(4.0));
    rest.append(&separator());
    let table = gtk::Grid::builder().column_spacing(px(16.0)).row_spacing(px(6.0)).build();
    let mono = if is_console() { "mono" } else { "version" };
    for (row, (key, value)) in (0..).zip(lines) {
        let (key, value) = (label(key, &["fact", mono]), label(value, &[mono]));
        key.set_ellipsize(EllipsizeMode::None);
        value.set_hexpand(true);
        whole_on_hover(&value);
        table.attach(&key, 0, row, 1, 1);
        table.attach(&value, 1, row, 1, 1);
    }
    rest.append(&table);
    if !commits.is_empty() {
        rest.append(&separator());
        rest.append(&rows(commits));
        rest.set_vexpand(true);
    }
    place.append(&rest);
}

/// The last commits, as many as there is room for.
fn rows(commits: &[[String; 3]]) -> Rows {
    let rows = Rows::new(COMMITS, 0);
    rows.set_vexpand(true);
    for [id, title, age] in commits {
        let row = line(12.0);
        row.add_css_class("commit");
        let (id, title, age) = (label(id, &["mono", "dim"]), label(title, &["mono"]), data(age));
        id.set_ellipsize(EllipsizeMode::None);
        age.set_ellipsize(EllipsizeMode::None);
        title.set_hexpand(true);
        whole_on_hover(&title);
        row.append(&id);
        row.append(&title);
        row.append(&age);
        rows.add(&row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::pull::Commit;

    #[test]
    fn what_waits_comes_first() {
        let commit = |title: &str| Commit { title: title.into(), ..Commit::default() };
        let remote = Remote {
            changed: 2,
            ahead: 1,
            waiting: vec![commit("Add helix")],
            recent: vec![commit("Add a printer")],
            ..Remote::default()
        };
        let known = |remote| Data { is_loaded: true, remote: Some(remote), ..Data::default() };
        let names = |known: &Data| lines(known, true).into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        assert_eq!(names(&known(remote.clone())), ["Server", "Server", "Changes"]);
        assert_eq!(leads_to(&known(remote.clone())), Page::Settings);
        let quiet = Remote { changed: 0, ahead: 0, waiting: Vec::new(), ..remote };
        assert_eq!(names(&known(quiet)), ["Changes", "Commit"]);
    }

    #[test]
    fn no_folder_is_no_answer() {
        assert!(matches!(story(&Data::default(), true), Story::Folder { path, .. } if path == "Reading"));
        let known = Data { is_loaded: true, ..Data::default() };
        assert!(matches!(story(&known, true), Story::Nothing("Not found", _)));
    }
}
