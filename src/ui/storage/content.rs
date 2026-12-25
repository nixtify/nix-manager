//! What is in the chosen part of the store, the largest packages first.

use std::{cell::RefCell, rc::Rc};

use gtk::prelude::*;

use super::{
    super::{
        App,
        drawings::Blocks,
        list::{List, Row},
        pane::Pane,
        widgets::{label, px, set_text},
        words,
    },
    Quiet, Silence, package, parts,
};
use crate::engine::usage::{self, Part};

/// How wide a row has to be at 100% before there are two of them side by side, and its blocks.
const WIDTH: f32 = 480.0;
const BLOCKS: f32 = 108.0;
/// More letters than this say less than a number of versions.
const VERSIONS: usize = 24;

pub struct Content {
    pub pane: Pane,
    count: gtk::Label,
    about: gtk::Label,
    list: List<Package>,
    shown: RefCell<(Part, usage::Content)>,
    quiet: Quiet,
}

impl Content {
    pub fn new() -> Self {
        let pane = Pane::new("What is in it");
        let count = label("", &["caption"]);
        pane.set_aside(&count);
        let about = label("", &["caption", "about"]);
        pane.add_row(&about);
        let list = List::new(WIDTH, 2, Package::new);
        pane.set_content(&list.widget);
        Self { pane, count, about, list, shown: RefCell::default(), quiet: Quiet::new() }
    }

    pub fn update(&self, app: &Rc<App>) {
        let part = app.choices.borrow().part;
        let (name, sentence) = parts::words(part);
        self.pane.set_title(name);
        set_text(&self.about, sentence);
        self.about.set_tooltip_text(Some(sentence));
        let content = app.data.borrow().usage.contents.get(&part).cloned().unwrap_or_default();
        let count = content.count();
        set_text(&self.count, &words::count(count, "package"));
        // Without a text it would still cut the frame of the pane.
        self.count.set_visible(count > 0);
        let silence = Silence::of(app).or_else(|| (count == 0).then(|| nothing(part)));
        self.quiet.say(app, &self.pane, silence);
        let is_other_part = self.shown.borrow().0 != part;
        let now = (part, content);
        if *self.shown.borrow() != now {
            self.list.set(rows(&now.1));
            self.shown.replace(now);
        }
        if is_other_part {
            self.list.start();
        }
    }
}

fn nothing(part: Part) -> Silence {
    match part {
        Part::Programs => Silence::Nothing("No programs of your own", "All of them belong to the system."),
        Part::Older => Silence::Nothing("No older generations", "There is only the system that you use."),
        Part::Free => Silence::Nothing("Nothing to clean up", "Something needs all that is in the store."),
        Part::System | Part::Other => Silence::Nothing("Nothing", "There is nothing else in the store."),
    }
}

/// What one row shows.
struct Shown {
    name: String,
    versions: String,
    hint: String,
    size: u64,
    /// Compared to the largest one. Nothing for many small things together.
    part: Option<f64>,
}

fn rows(content: &usage::Content) -> Vec<Shown> {
    let most = content.largest.first().map_or(1, |item| item.size.max(1));
    let row = |item: &usage::Item| {
        let (versions, hint) = versions(item);
        let part = Some(item.size as f64 / most as f64);
        Shown { name: package(&item.name).into(), versions, hint, size: item.size, part }
    };
    let (count, size) = content.others;
    let others = (count > 0).then(|| Shown {
        name: format!("{} more", words::thousands(count)),
        versions: "all of them smaller".into(),
        hint: String::new(),
        size,
        part: None,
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

/// A row: name and versions, blocks for the size compared to the largest one, and the size.
struct Package {
    widget: gtk::Box,
    name: gtk::Label,
    versions: gtk::Label,
    blocks: Blocks,
    size: gtk::Label,
}

impl Package {
    fn new() -> Self {
        let widget = gtk::Box::builder()
            .spacing(px(10.0))
            .css_classes(["package"])
            .accessible_role(gtk::AccessibleRole::ListItem)
            .build();
        let (name, versions) = (label("", &[]), label("", &["caption", "version"]));
        versions.set_hexpand(true);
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
        widget.append(&name);
        widget.append(&versions);
        widget.append(&blocks.area);
        widget.append(&size);
        Self { widget, name, versions, blocks, size }
    }
}

impl Row for Package {
    type Of = Shown;

    fn key(shown: &Shown) -> &str {
        &shown.name
    }

    fn widget(&self) -> gtk::Widget {
        self.widget.clone().upcast()
    }

    fn show(&self, shown: &Shown) {
        set_text(&self.name, &shown.name);
        set_text(&self.versions, &shown.versions);
        self.versions.set_tooltip_text((!shown.hint.is_empty()).then_some(&shown.hint));
        set_text(&self.size, &words::size(shown.size));
        self.blocks.area.set_opacity(if shown.part.is_some() { 1.0 } else { 0.0 });
        self.blocks.show(shown.part.unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, versions: &[&str], paths: usize, size: u64) -> usage::Item {
        let versions = versions.iter().map(ToString::to_string).collect();
        usage::Item { name: name.into(), versions, paths, size }
    }

    #[test]
    fn versions_fit_into_a_line() {
        let said = |all: &[&str], paths| versions(&item("a", all, paths, 1));
        assert_eq!(said(&["17", "21", "25"], 3), ("17, 21, 25".into(), String::new()));
        assert_eq!(said(&[], 1), (String::new(), String::new()));
        assert_eq!(said(&[], 14).0, "14 times");
        let long = ["0-unstable-2026-01-02", "0-unstable-2026-02-03"];
        assert_eq!(said(&long, 2), ("2 versions".into(), long.join(", ")));
        assert_eq!(said(&["7.2.2-with-a-very-long-name-behind-it"], 1).1, "");
    }

    #[test]
    fn rows_add_up() {
        let largest = vec![item("firefox", &["1"], 1, 400), item("source", &[], 3, 100)];
        let rows = rows(&usage::Content { largest, others: (1200, 50) });
        let seen: Vec<_> = rows.iter().map(|row| (row.name.as_str(), row.size, row.part)).collect();
        assert_eq!(
            seen,
            [("firefox", 400, Some(1.0)), ("source code", 100, Some(0.25)), ("1,200 more", 50, None)]
        );
    }
}
