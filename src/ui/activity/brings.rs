//! What a new system brings, in groups: its sources, its switches, and its packages where people would look for them.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
};

use gtk::prelude::*;

use super::super::{
    list::{List, Row},
    versions,
    widgets::set_class,
    words,
};
use crate::{
    engine::{
        parts::Part,
        prepare::Prepared,
        store::{Change, Kind},
    },
    view::system::title,
};

pub enum Entry {
    /// The name of a group, and how many belong to it.
    Group(&'static str, usize),
    /// The room above a group.
    Gap(String),
    /// Something that has a new value: its key, its name, and the value before and after.
    Value(String, String, String, String),
    Package(versions::Entry),
}

/// The list, ready to be put into a pane.
pub fn list(prepared: &Prepared) -> List<Line> {
    let prepared = Rc::new(prepared.clone());
    // Which packages are open is of no use to anybody once the job is gone, and it is a part of nothing else.
    let open = RefCell::new(BTreeSet::new());
    let all = entries(&prepared, &open.borrow());
    let values = all.iter().filter_map(|entry| match entry {
        Entry::Value(_, _, before, after) => Some((before.clone(), after.clone())),
        _ => None,
    });
    let columns = Rc::new(Cell::new(versions::columns(&prepared.changes.list, values)));
    // In one column, because a second one would begin in the middle of a group.
    let list = List::new(0.0, 1, move || Line(versions::Line::new(&columns)));
    list.set(all);
    list.when_turned(move |entry| {
        if let Entry::Package(versions::Entry { key, opens: Some(is_open), .. }) = entry {
            let mut open = open.borrow_mut();
            if *is_open {
                open.remove(key)
            } else {
                open.insert(key.clone())
            };
        }
        entries(&prepared, &open.borrow())
    });
    list
}

fn entries(prepared: &Prepared, open: &BTreeSet<String>) -> Vec<Entry> {
    let short = |revision: &str| words::short(revision).to_string();
    let source = |(name, before, after): (String, String, String)| {
        Entry::Value(format!("source {name}"), name, short(&before), short(&after))
    };
    let sources = prepared.sources().into_iter().map(source).collect();
    let switches = prepared.switches.iter();
    let switches = switches
        .map(|(key, value)| Entry::Value(format!("switch {key}"), title(key), String::new(), value.text()));
    let mut groups: Vec<(&str, Vec<Entry>)> = vec![("Sources", sources), ("Switches", switches.collect())];
    for part in Part::ALL {
        let is_here = |change: &&Change| change.kind != Kind::Rebuilt && Part::of(change) == part;
        let packages = prepared.changes.list.iter().filter(is_here);
        let rows = packages.flat_map(|change| versions::unfold(change, open));
        groups.push((part.name(), rows.map(Entry::Package).collect()));
    }
    let mut entries = Vec::new();
    for (name, group) in groups.into_iter().filter(|(_, group)| !group.is_empty()) {
        if !entries.is_empty() {
            entries.push(Entry::Gap(format!("above {name}")));
        }
        let is_own = |entry: &&Entry| !Line::is_below(entry);
        entries.push(Entry::Group(name, group.iter().filter(is_own).count()));
        entries.extend(group);
    }
    entries
}

pub struct Line(versions::Line);

impl Row for Line {
    type Of = Entry;

    fn key(entry: &Entry) -> &str {
        match entry {
            Entry::Group(name, _) => name,
            Entry::Gap(name) => name,
            Entry::Value(key, ..) => key,
            Entry::Package(package) => &package.key,
        }
    }

    fn opens(entry: &Entry) -> Option<bool> {
        if let Entry::Package(package) = entry { package.opens } else { None }
    }

    fn is_below(entry: &Entry) -> bool {
        matches!(entry, Entry::Package(package) if package.is_below)
    }

    fn widget(&self) -> gtk::Widget {
        self.0.widget.clone().upcast()
    }

    fn show(&self, entry: &Entry) {
        let line = &self.0;
        match entry {
            Entry::Group(name, count) => line.write(None, name, "", &count.to_string()),
            Entry::Gap(_) => line.write(None, "", "", ""),
            Entry::Value(_, name, before, after) => line.write(Some(Kind::Updated), name, before, after),
            Entry::Package(package) => line.show(package),
        }
        set_class(&line.widget, "heads", matches!(entry, Entry::Group(..)));
        set_class(&line.widget, "gap", matches!(entry, Entry::Gap(_)));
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
        let entries = entries(&prepared, &BTreeSet::new());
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
