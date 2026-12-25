//! Earlier versions of the chosen folder. Who chooses one sees above what would change.

use std::{cell::RefCell, rc::Rc};

use gtk::{pango::EllipsizeMode, prelude::*};

use super::{
    super::{
        App,
        list::{List, Row},
        pane::Pane,
        widgets::{label, line, set_text},
        words,
    },
    MOMENT, who,
};
use crate::engine::dots::Standing;

#[derive(Clone, Debug, PartialEq)]
struct Version {
    id: String,
    time: i64,
    who: String,
    /// Something about it that is not usual.
    note: &'static str,
}

struct VersionRow {
    widget: gtk::Box,
    time: gtk::Label,
    who: gtk::Label,
    note: gtk::Label,
}

impl VersionRow {
    fn new() -> Self {
        let widget = line(12.0);
        widget.add_css_class("folder");
        let [time, who, note] =
            [&["version"][..], &["quiet"], &["caption"]].map(|classes| label("", classes));
        time.set_ellipsize(EllipsizeMode::None);
        time.set_width_chars(MOMENT);
        note.set_ellipsize(EllipsizeMode::None);
        who.set_hexpand(true);
        for part in [&time, &who, &note] {
            widget.append(part);
        }
        Self { widget, time, who, note }
    }
}

impl Row for VersionRow {
    type Of = Version;

    fn key(of: &Version) -> &str {
        &of.id
    }

    fn widget(&self) -> gtk::Widget {
        self.widget.clone().upcast()
    }

    fn show(&self, of: &Version) {
        set_text(&self.time, &words::moment(of.time));
        set_text(&self.who, &of.who);
        set_text(&self.note, of.note);
    }
}

pub struct Earlier {
    pub pane: Pane,
    list: List<VersionRow>,
    shows: RefCell<Vec<Version>>,
    reason: RefCell<Option<&'static str>>,
}

impl Earlier {
    pub fn new(app: &Rc<App>, opened: impl Fn() + 'static) -> Self {
        let pane = Pane::new("Earlier");
        let list = List::new(200.0, 1, VersionRow::new);
        let choosing = Rc::clone(app);
        list.when_chosen(move |version| {
            let folder = choosing.choices.borrow().dots.folder.clone();
            choosing.choose_dots(folder, version.map(|version| version.id.clone()));
        });
        list.when_opened(move |_| opened());
        list.open_at_once();
        pane.set_content(&list.widget);
        Self { pane, list, shows: RefCell::default(), reason: RefCell::default() }
    }

    pub fn update(&self, app: &App) {
        let chosen = app.choices.borrow().dots.version.clone();
        let known = app.dots.borrow();
        let own = known.place.as_ref().map_or("", |dots| &dots.computer);
        let look = known.look.as_ref();
        let versions: Vec<Version> = look.map_or(Vec::new(), |look| {
            let versions = look.versions.iter().enumerate();
            let is_newest =
                |at| at == 0 && look.folder.unsent == 0 && look.folder.standing == Standing::Linked;
            versions
                .map(|(at, commit)| Version {
                    id: commit.id.clone(),
                    time: commit.time,
                    who: who(commit, own),
                    note: if is_newest(at) { "as it is now" } else { "" },
                })
                .collect()
        });
        let reason = match look {
            Some(_) if versions.is_empty() => Some("Nothing yet"),
            _ => None,
        };
        // The list says so when the chosen version is not in it, and then nothing may be borrowed.
        drop(known);
        if *self.shows.borrow() != versions {
            self.shows.replace(versions.clone());
            self.list.set(versions);
        }
        self.list.choose(chosen.as_deref());
        if self.reason.replace(reason) != reason {
            let words = reason.map(|reason| {
                let words = label(reason, &["quiet"]);
                words.set_halign(gtk::Align::Center);
                words.upcast()
            });
            self.pane.say(words.as_ref());
        }
    }
}
