//! What is in the chosen part of the store: the largest packages first, and above them who needs it if that is a
//! question.

use std::{cell::RefCell, rc::Rc};

use gtk::{glib::markup_escape_text, prelude::*};

use super::{
    super::{
        App,
        drawings::Blocks,
        list::{List, Row},
        pane::Pane,
        widgets::{column, label, line, px, set_text},
        words,
    },
    Quiet, Silence, listed, name, parts,
};
use crate::engine::usage::{self, Keeper, Part, SMALL, Usage};

/// How wide a row has to be at 100% before there are two of them side by side, and its blocks.
const WIDTH: f32 = 480.0;
const BLOCKS: f32 = 63.0;
/// More letters than this say less than a number of versions.
const VERSIONS: usize = 24;

pub struct Content {
    pub pane: Pane,
    count: gtk::Label,
    /// They stand still above the list.
    keepers: gtk::Box,
    rows: [Entry; 4],
    list: List<Entry>,
    shown: RefCell<(Part, Vec<Shown>, usage::Content)>,
    quiet: Quiet,
}

impl Content {
    pub fn new() -> Self {
        let pane = Pane::new("What is in it");
        let count = label("", &["caption"]);
        pane.set_aside(&count);
        let (keepers, rows) = (column(0.0), std::array::from_fn(|_| Entry::new()));
        keepers.add_css_class("keepers");
        keepers.set_visible(false);
        for row in &rows {
            keepers.append(&row.widget);
        }
        pane.add_row(&keepers);
        let list = List::new(WIDTH, 2, Entry::new);
        pane.set_content(&list.widget);
        Self { pane, count, keepers, rows, list, shown: RefCell::default(), quiet: Quiet::new() }
    }

    pub fn update(&self, app: &Rc<App>) {
        let part = app.choices.borrow().part;
        let data = app.data.borrow();
        let content = data.usage.contents.get(&part).cloned().unwrap_or_default();
        let keepers = if part == Part::Other { keepers(&data.usage) } else { Vec::new() };
        self.pane.set_title(parts::words(part).0);
        let count = content.count();
        set_text(&self.count, &words::count(count, "package"));
        // Without a text it would still cut the frame of the pane.
        self.count.set_visible(count > 0);
        let silence = Silence::of(app).or_else(|| (count == 0).then(|| nothing(part)));
        self.quiet.say(app, &self.pane, silence);

        let now = (part, keepers, content);
        if *self.shown.borrow() == now {
            return;
        }
        for (at, row) in self.rows.iter().enumerate() {
            row.widget.set_visible(at < now.1.len());
            now.1.get(at).into_iter().for_each(|shown| row.show(shown));
        }
        self.keepers.set_visible(!now.1.is_empty());
        self.list.set(packages(&now.2));
        if self.shown.replace(now).0 != part {
            self.list.start();
        }
    }
}

fn nothing(part: Part) -> Silence {
    match part {
        Part::Programs => Silence::Nothing("No programs of your own", "All of them belong to the system."),
        Part::Older => Silence::Nothing("No older generations", "There is only the system that you use."),
        Part::Free => Silence::Nothing("Nothing to clean up", "Something needs all that is in the store."),
        Part::Other => Silence::Nothing("Nothing else", "No build and no program needs anything of its own."),
        Part::System => Silence::Nothing("Nothing", "The store has nothing of this system."),
    }
}

/// What one row shows.
#[derive(Clone, Debug, Default, PartialEq)]
struct Shown {
    name: String,
    /// Quiet words after the name, and more of them for whoever points at it.
    about: String,
    hint: String,
    size: u64,
    /// Compared to the largest one or to all. Nothing for many small things together.
    part: Option<f64>,
}

/// Who needs what is in use elsewhere. Together they are all of it.
fn keepers(usage: &Usage) -> Vec<Shown> {
    let links = |is_shell: bool| {
        let holders = usage.holders.iter().filter(|holder| holder.link.shell().is_some() == is_shell);
        holders.map(|holder| name(&holder.link)).collect::<Vec<_>>()
    };
    let row = |(keeper, size): (&Keeper, &u64)| {
        let (name, needed_by) = match keeper {
            Keeper::Running => ("Running programs", usage.running.0.clone()),
            Keeper::Builds => ("Builds", links(false)),
            Keeper::Shells => ("Dev shells", links(true)),
            Keeper::Several => ("Several of these", Vec::new()),
        };
        Shown {
            name: name.into(),
            about: listed(&needed_by),
            hint: needed_by.join("\n"),
            size: *size,
            part: Some(*size as f64 / usage.other.max(1) as f64),
        }
    };
    let mut rows: Vec<Shown> = usage.keepers.iter().filter(|(_, size)| **size >= SMALL).map(row).collect();
    // What several of them need stays the last one, because it needs the others to be understood.
    let last = rows.len() - usize::from(rows.last().is_some_and(|row| row.about.is_empty()));
    rows[..last].sort_by_key(|row| std::cmp::Reverse(row.size));
    rows
}

fn packages(content: &usage::Content) -> Vec<Shown> {
    let most = content.largest.first().map_or(1, |item| item.size.max(1));
    let row = |item: &usage::Item| {
        let (about, hint) = versions(item);
        let part = Some(item.size as f64 / most as f64);
        Shown { name: item.name.clone(), about, hint, size: item.size, part }
    };
    let (count, size) = content.others;
    let others = (count > 0).then(|| Shown {
        name: format!("{} more", words::thousands(count)),
        about: "all of them smaller".into(),
        size,
        ..Shown::default()
    });
    content.largest.iter().map(row).chain(others).collect()
}

/// Several versions of a package in one line, and what there is to say about them on pointing.
fn versions(item: &usage::Item) -> (String, String) {
    let all = item.versions.join(", ");
    match item.versions.len() {
        0 if item.paths > 1 => (format!("{} times", words::thousands(item.paths)), String::new()),
        0 | 1 => (all, String::new()),
        count if all.len() > VERSIONS => (words::count(count, "version"), all),
        _ => (all, String::new()),
    }
}

/// A row: a name with quiet words after it, blocks for the size, and the size.
struct Entry {
    widget: gtk::Box,
    /// One label for all words, so that a small window takes the quiet ones first and the numbers stay in their column.
    words: gtk::Label,
    blocks: Blocks,
    size: gtk::Label,
}

impl Entry {
    fn new() -> Self {
        let widget = line(12.0);
        widget.add_css_class("package");
        widget.set_accessible_role(gtk::AccessibleRole::ListItem);
        let words = label("", &[]);
        words.set_hexpand(true);
        let blocks = Blocks::new(8.0);
        blocks.area.set_hexpand(false);
        blocks.area.set_size_request(px(BLOCKS), -1);
        blocks.area.set_valign(gtk::Align::Center);
        // The number beside them says the same.
        blocks.area.set_accessible_role(gtk::AccessibleRole::Presentation);
        blocks.tint(|palette| palette.secondary);
        let size = label("", &["version"]);
        size.set_width_chars(8);
        size.set_xalign(1.0);
        size.set_ellipsize(gtk::pango::EllipsizeMode::None);
        widget.append(&words);
        widget.append(&blocks.area);
        widget.append(&size);
        Self { widget, words, blocks, size }
    }
}

impl Row for Entry {
    type Of = Shown;

    fn key(shown: &Shown) -> &str {
        &shown.name
    }

    fn widget(&self) -> gtk::Widget {
        self.widget.clone().upcast()
    }

    fn show(&self, shown: &Shown) {
        let (name, about) = (markup_escape_text(&shown.name), markup_escape_text(&shown.about));
        self.words.set_markup(&format!("{name} <span alpha=\"65%\">{about}</span>"));
        self.words.set_tooltip_text((!shown.hint.is_empty()).then_some(&shown.hint));
        set_text(&self.size, &words::size(shown.size));
        self.blocks.area.set_opacity(if shown.part.is_some() { 1.0 } else { 0.0 });
        self.blocks.show(shown.part.unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{links::Link, usage::Holder};

    fn item(name: &str, versions: &[&str], paths: usize, size: u64) -> usage::Item {
        let versions = versions.iter().map(ToString::to_string).collect();
        usage::Item { name: name.into(), versions, paths, size }
    }

    #[test]
    fn versions_fit_into_a_line() {
        let said = |all: &[&str], paths| versions(&item("a", all, paths, 1));
        assert_eq!(said(&["17", "21", "25"], 3), ("17, 21, 25".into(), String::new()));
        assert_eq!(said(&[], 1), (String::new(), String::new()));
        assert_eq!(said(&[], 1400).0, "1,400 times");
        let long = ["0-unstable-2026-01-02", "0-unstable-2026-02-03"];
        assert_eq!(said(&long, 2), ("2 versions".into(), long.join(", ")));
        assert_eq!(said(&["7.2.2-with-a-very-long-name-behind-it"], 1).1, "");
    }

    #[test]
    fn rows_add_up() {
        let largest = vec![item("firefox", &["1"], 1, 400), item("source", &[], 3, 100)];
        let rows = packages(&usage::Content { largest, others: (1200, 50) });
        let seen: Vec<_> = rows.iter().map(|row| (row.name.as_str(), row.size, row.part)).collect();
        assert_eq!(
            seen,
            [("firefox", 400, Some(1.0)), ("source", 100, Some(0.25)), ("1,200 more", 50, None)]
        );
    }

    #[test]
    fn keepers_have_names() {
        let holder = |place: &str| Holder {
            link: Link { places: vec![place.into()], ..Link::default() },
            ..Holder::default()
        };
        let sizes = [(Keeper::Running, 10), (Keeper::Builds, 60), (Keeper::Shells, 0), (Keeper::Several, 30)];
        let usage = Usage {
            other: 100 * SMALL,
            keepers: sizes.map(|(keeper, size)| (keeper, size * SMALL)).into(),
            holders: vec![holder("/srv/a/result"), holder("/srv/b/result")],
            running: (vec!["mpv".into()], 10 * SMALL),
            ..Usage::default()
        };
        let rows = keepers(&usage);
        let seen: Vec<_> = rows.iter().map(|row| (&*row.name, &*row.about, row.part.unwrap())).collect();
        assert_eq!(
            seen,
            [
                ("Builds", "/srv/a/result, /srv/b/result", 0.6),
                ("Running programs", "mpv", 0.1),
                ("Several of these", "", 0.3)
            ]
        );
        assert_eq!(keepers(&Usage::default()), []);
    }
}
