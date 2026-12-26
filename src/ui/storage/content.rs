//! What is in the chosen part of the store: the largest packages first, and above them who needs it if that is a
//! question.

use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

use gtk::{glib::markup_escape_text, prelude::*};

use super::{
    super::{
        App,
        drawings::Blocks,
        list::{Arrow, List, Row},
        page::{Page, What},
        pane::Pane,
        widgets::{column, copy_text, label, line, px, set_text, small_icon},
        words,
    },
    NAMES, Quiet, Silence, listed, name, parts,
    why::why,
};
use crate::engine::usage::{self, Keeper, Part, SMALL, Usage};

/// How wide a row has to be at 100% before there are two of them side by side, and its blocks.
const WIDTH: f32 = 480.0;
const BLOCKS: f32 = 63.0;

pub struct Content {
    pub pane: Pane,
    count: gtk::Label,
    /// They stand still above the list.
    keepers: gtk::Box,
    rows: [Entry; 4],
    list: List<Entry>,
    shown: RefCell<(Part, Vec<Shown>, usage::Content, BTreeSet<String>)>,
    quiet: Quiet,
}

impl Content {
    pub fn new(app: &Rc<App>) -> Self {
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
        let acting = Rc::clone(app);
        list.when_opened(move |shown: &Shown| act(&acting, shown));
        pane.set_content(&list.widget);
        Self { pane, count, keepers, rows, list, shown: RefCell::default(), quiet: Quiet::new() }
    }

    pub fn update(&self, app: &Rc<App>) {
        let (part, open) = (app.choices.borrow().part, app.choices.borrow().unfolded.clone());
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

        let now = (part, keepers, content, open);
        if *self.shown.borrow() == now {
            return;
        }
        for (at, row) in self.rows.iter().enumerate() {
            row.widget.set_visible(at < now.1.len());
            now.1.get(at).into_iter().for_each(|shown| row.show(shown));
        }
        self.keepers.set_visible(!now.1.is_empty());
        self.list.set(packages(part, &now.2, &now.3));
        if self.shown.replace(now).0 != part {
            self.list.start();
        }
    }
}

/// Shows the versions of a package or hides them, and copies the place of one of them.
fn act(app: &Rc<App>, shown: &Shown) {
    if let Some(is_open) = shown.opens {
        let mut choices = app.choices.borrow_mut();
        if is_open {
            choices.unfolded.remove(&shown.key)
        } else {
            choices.unfolded.insert(shown.key.clone())
        };
        drop(choices);
        app.changed_on(&[Page::Storage], What::CHOICE);
    } else if !shown.paths.is_empty() {
        copy_text(&shown.paths.join("\n"));
        app.tell(format!("Copied {}", words::count(shown.paths.len(), "path")), false);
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
    key: String,
    name: String,
    /// Quiet words after the name, and more of them for whoever points at it.
    about: String,
    hint: String,
    size: u64,
    /// Compared to the largest one or to all. Nothing for many small things together.
    part: Option<f64>,
    /// Whether its versions are shown, if there are several.
    opens: Option<bool>,
    /// Where one of these versions is in the store. Only its row has this.
    paths: Vec<String>,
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
            about: listed(&needed_by, NAMES),
            hint: needed_by.join("\n"),
            size: *size,
            part: Some(*size as f64 / usage.other.max(1) as f64),
            ..Shown::default()
        }
    };
    let mut rows: Vec<Shown> = usage.keepers.iter().filter(|(_, size)| **size >= SMALL).map(row).collect();
    // What several of them need stays the last one, because it needs the others to be understood.
    let last = rows.len() - usize::from(rows.last().is_some_and(|row| row.about.is_empty()));
    rows[..last].sort_by_key(|row| std::cmp::Reverse(row.size));
    rows
}

fn packages(part: Part, content: &usage::Content, open: &BTreeSet<String>) -> Vec<Shown> {
    let most = content.largest.first().map_or(1, |item| item.size.max(1)) as f64;
    let rows = |item: &usage::Item| {
        let count = item.versions.iter().filter(|version| !version.number.is_empty()).count();
        let opens = (count > 1).then(|| open.contains(&item.name));
        let about = match count {
            0 if item.paths > 1 => format!("{} times", words::thousands(item.paths)),
            0 => String::new(),
            1 => item.versions[0].number.clone(),
            _ => words::count(count, "version"),
        };
        let own = Shown {
            key: item.name.clone(),
            name: item.name.clone(),
            about,
            size: item.size,
            part: Some(item.size as f64 / most),
            opens,
            ..Shown::default()
        };
        let below: Vec<Shown> = match opens {
            Some(true) => item.versions.iter().map(|one| version(part, &item.name, one, most)).collect(),
            _ => Vec::new(),
        };
        std::iter::once(own).chain(below)
    };
    let (count, size) = content.others;
    let others = (count > 0).then(|| Shown {
        key: "more".into(),
        name: format!("{} more", words::thousands(count)),
        about: "all of them smaller".into(),
        size,
        ..Shown::default()
    });
    content.largest.iter().flat_map(rows).chain(others).collect()
}

/// The row of one version.
fn version(part: Part, package: &str, version: &usage::Version, most: f64) -> Shown {
    let (about, names) = why(package, part, &version.need);
    let hint = [names.join("\n"), version.paths.join("\n"), "Enter or a click copies this".into()];
    Shown {
        key: format!("{package} {}", version.number),
        name: if version.number.is_empty() { "No version".into() } else { version.number.clone() },
        about,
        hint: hint.into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n\n"),
        size: version.size,
        part: Some(version.size as f64 / most),
        opens: None,
        paths: version.paths.clone(),
    }
}

/// A row: a name with quiet words after it, blocks for the size, and the size.
struct Entry {
    widget: gtk::Box,
    turn: Arrow,
    /// Says that a click copies something.
    copy: gtk::DrawingArea,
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
        let (turn, copy, words) = (Arrow::new(), small_icon("copy"), label("", &[]));
        copy.add_css_class("copies");
        copy.set_valign(gtk::Align::Center);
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
        widget.append(&turn.0);
        widget.append(&words);
        widget.append(&copy);
        widget.append(&blocks.area);
        widget.append(&size);
        Self { widget, turn, copy, words, blocks, size }
    }
}

impl Row for Entry {
    type Of = Shown;

    fn key(shown: &Shown) -> &str {
        &shown.key
    }

    fn opens(shown: &Shown) -> Option<bool> {
        shown.opens
    }

    fn is_below(shown: &Shown) -> bool {
        !shown.paths.is_empty()
    }

    fn widget(&self) -> gtk::Widget {
        self.widget.clone().upcast()
    }

    fn show(&self, shown: &Shown) {
        let (name, about) = (markup_escape_text(&shown.name), markup_escape_text(&shown.about));
        self.words.set_markup(&format!("{name} <span alpha=\"65%\">{about}</span>"));
        self.turn.show(shown.opens);
        self.copy.set_visible(!shown.paths.is_empty());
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

    fn item(name: &str, numbers: &[&str], paths: usize, size: u64) -> usage::Item {
        let version = |number: &&str| usage::Version {
            number: number.to_string(),
            size: size / numbers.len() as u64,
            paths: vec![format!("/nix/store/0-{name}-{number}")],
            ..usage::Version::default()
        };
        usage::Item { name: name.into(), versions: numbers.iter().map(version).collect(), paths, size }
    }

    fn rows(item: usage::Item, open: &[&str]) -> Vec<Shown> {
        let open = open.iter().map(ToString::to_string).collect();
        packages(Part::Free, &usage::Content { largest: vec![item], others: (0, 0) }, &open)
    }

    #[test]
    fn several_versions_are_a_number() {
        let said = |numbers: &[&str], paths| {
            let rows = rows(item("a", numbers, paths, 1), &["b"]);
            assert_eq!(rows.len(), 1);
            (rows[0].about.clone(), rows[0].opens)
        };
        assert_eq!(said(&["25", "21"], 3), ("2 versions".into(), Some(false)));
        assert_eq!(said(&["25"], 2), ("25".into(), None));
        // Something without a version beside it is no other version.
        assert_eq!(said(&["25", ""], 2), ("25".into(), None));
        assert_eq!(said(&[], 1), (String::new(), None));
        assert_eq!(said(&[], 1400), ("1,400 times".into(), None));
    }

    #[test]
    fn versions_stand_below_their_package() {
        let rows = rows(item("gtk", &["4.2", "4.1", ""], 3, 300), &["gtk"]);
        let seen: Vec<_> = rows.iter().map(|row| (&*row.name, &*row.about, row.size, row.part)).collect();
        let third = Some(1.0 / 3.0);
        assert_eq!(
            seen,
            [
                ("gtk", "2 versions", 300, Some(1.0)),
                ("4.2", "nothing needs it", 100, third),
                ("4.1", "nothing needs it", 100, third),
                ("No version", "nothing needs it", 100, third)
            ]
        );
        assert!(!Entry::is_below(&rows[0]) && rows[1..].iter().all(Entry::is_below));
        let keys: BTreeSet<_> = rows.iter().map(|row| &row.key).collect();
        assert_eq!(keys.len(), rows.len());
    }

    #[test]
    fn rows_add_up() {
        let largest = vec![item("firefox", &["1"], 1, 400), item("source", &[], 3, 100)];
        let content = usage::Content { largest, others: (1200, 50) };
        let rows = packages(Part::System, &content, &BTreeSet::new());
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
