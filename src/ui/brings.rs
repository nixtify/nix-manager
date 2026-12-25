//! What a new system brings, in groups: its sources, its switches, and its packages where people would look for them.

use std::{cell::Cell, rc::Rc};

use gtk::prelude::*;

use super::{
    diff::{self, usual},
    list::{List, Row},
    system,
    widgets::set_class,
    words,
};
use crate::engine::{
    parts::Part,
    prepare::Prepared,
    store::{Change, Kind},
};

/// How wide a row has to be at 100%, before there are two of them side by side.
const WIDTH: f32 = 330.0;

pub enum Entry {
    /// The name of a group, and how many belong to it.
    Group(&'static str, usize),
    /// The room above a group.
    Gap(String),
    /// Something that has a new value: its key, its name, and the value before and after.
    Value(String, String, String, String),
    Package(Change),
}

/// The list, ready to be put into a pane.
pub fn list(prepared: &Prepared) -> List<Line> {
    let entries = entries(prepared);
    let versions = |entry: &Entry| match entry {
        Entry::Value(_, _, before, after) => Some((before.clone(), after.clone())),
        Entry::Package(change) => Some((change.before.clone(), change.after.clone())),
        _ => None,
    };
    let versions: Vec<(String, String)> = entries.iter().filter_map(versions).collect();
    let widths = (usual(versions.iter().map(|both| &*both.0)), usual(versions.iter().map(|both| &*both.1)));
    let widths = Rc::new(Cell::new(widths));
    let list = List::new(WIDTH, 2, move || Line(diff::Line::new(&widths)));
    list.set(entries);
    list
}

fn entries(prepared: &Prepared) -> Vec<Entry> {
    let short = |revision: &str| words::short(revision).to_string();
    let source = |(name, before, after): (String, String, String)| {
        Entry::Value(format!("source {name}"), name, short(&before), short(&after))
    };
    let sources = prepared.sources().into_iter().map(source).collect();
    let switches = prepared.switches.iter();
    let switches = switches.map(|(key, value)| {
        Entry::Value(format!("switch {key}"), system::title(key), String::new(), value.text())
    });
    let mut groups: Vec<(&str, Vec<Entry>)> = vec![("Sources", sources), ("Switches", switches.collect())];
    for part in Part::ALL {
        let is_here = |change: &&Change| change.kind != Kind::Rebuilt && Part::of(change) == part;
        let packages = prepared.changes.list.iter().filter(is_here).cloned();
        groups.push((part.name(), packages.map(Entry::Package).collect()));
    }
    let mut entries = Vec::new();
    for (name, group) in groups.into_iter().filter(|(_, group)| !group.is_empty()) {
        if !entries.is_empty() {
            entries.push(Entry::Gap(format!("above {name}")));
        }
        entries.push(Entry::Group(name, group.len()));
        entries.extend(group);
    }
    entries
}

pub struct Line(diff::Line);

impl Row for Line {
    type Of = Entry;

    fn key(entry: &Entry) -> &str {
        match entry {
            Entry::Group(name, _) => name,
            Entry::Gap(name) => name,
            Entry::Value(key, ..) => key,
            Entry::Package(change) => &change.name,
        }
    }

    fn widget(&self) -> gtk::Widget {
        self.0.widget.clone().upcast()
    }

    fn show(&self, entry: &Entry) {
        let line = &self.0;
        match entry {
            Entry::Group(name, count) => line.show(None, name, "", &count.to_string()),
            Entry::Gap(_) => line.show(None, "", "", ""),
            Entry::Value(_, name, before, after) => line.show(Some(Kind::Updated), name, before, after),
            Entry::Package(change) => {
                let (before, after) = match change.kind {
                    Kind::Added => ("new", &*change.after),
                    Kind::Removed => (&*change.before, "removed"),
                    _ => (&*change.before, &*change.after),
                };
                line.show(Some(change.kind), &change.name, before, after);
            }
        }
        set_class(&line.widget, "heads", matches!(entry, Entry::Group(..)));
        set_class(&line.widget, "gap", matches!(entry, Entry::Gap(_)));
        set_class(&line.name, "dim", matches!(entry, Entry::Package(change) if !change.is_chosen));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{store::Changes, switches::Value};

    #[test]
    fn groups_come_in_order_and_only_with_something_in_them() {
        let change = |name: &str, kind: Kind, is_chosen: bool| Change {
            name: name.into(),
            kind,
            before: "1".into(),
            after: "2".into(),
            growth: 0,
            is_chosen,
        };
        let list = vec![
            change("firefox", Kind::Updated, true),
            change("systemd", Kind::Updated, false),
            change("libheif", Kind::Rebuilt, false),
        ];
        let mut prepared = Prepared::default();
        prepared.switches.insert("bluetooth".into(), Value::Switch(true));
        prepared.changes = Changes { list, ..Changes::default() };
        let entries = entries(&prepared);
        let keys: Vec<&str> = entries.iter().map(Line::key).collect();
        assert_eq!(
            keys,
            [
                "Switches",
                "switch bluetooth",
                "above System",
                "System",
                "systemd",
                "above Your programs",
                "Your programs",
                "firefox"
            ]
        );
    }
}
