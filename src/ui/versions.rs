//! The rows of a long list of changes. A package with several versions says how many there are, and opens into one row
//! for each of them.

use std::{cell::Cell, cmp::Ordering, collections::BTreeSet, rc::Rc};

use gtk::{pango::EllipsizeMode, prelude::*};

use super::{
    diff::{newer, sign, usual},
    list::Arrow,
    widgets::{label, px, set_class, set_text},
    words,
};
use crate::engine::{
    index,
    store::{Change, Kind},
};

/// A package that changes, or one of its versions.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: String,
    pub change: Change,
    /// Whether its versions are shown, if there are several.
    pub opens: Option<bool>,
    pub is_below: bool,
}

/// The rows of a package, with its versions below it if it is open.
pub fn unfold(change: &Change, open: &BTreeSet<String>) -> Vec<Entry> {
    let pairs = pairs(change);
    let key = change.name.clone();
    if pairs.len() < 2 {
        return vec![Entry { key, change: change.clone(), opens: None, is_below: false }];
    }
    let is_open = open.contains(&key);
    let version = |(before, after): (Option<&str>, Option<&str>)| {
        let kind = match (before, after) {
            (None, _) => Kind::Added,
            (_, None) => Kind::Removed,
            _ => Kind::Updated,
        };
        let [before, after] = [before, after].map(|version| version.unwrap_or_default().to_string());
        let key = format!("{key} {before} {after}");
        let change = Change { kind, before, after, ..change.clone() };
        Entry { key, change, opens: None, is_below: true }
    };
    let below = if is_open { pairs.into_iter().map(version).collect() } else { Vec::new() };
    let own = Entry { key: key.clone(), change: change.clone(), opens: Some(is_open), is_below: false };
    std::iter::once(own).chain(below).collect()
}

/// Which version comes after which, the newest first. As many as possible have one, and they begin as alike as possible.
pub fn pairs(change: &Change) -> Vec<(Option<&str>, Option<&str>)> {
    let (old, new) = (split(&change.before), split(&change.after));
    // How good the best way is to bring the rest of both sides together.
    let mut best = vec![vec![(0, 0); new.len() + 1]; old.len() + 1];
    let both = |best: &[Vec<(usize, usize)>], at: usize, to: usize| {
        let (count, alike) = best[at + 1][to + 1];
        (count + 1, alike + words::first_difference(old[at], new[to]))
    };
    for at in (0..old.len()).rev() {
        for to in (0..new.len()).rev() {
            best[at][to] = both(&best, at, to).max(best[at + 1][to]).max(best[at][to + 1]);
        }
    }
    let (mut at, mut to, mut pairs) = (0, 0, Vec::new());
    while at < old.len() || to < new.len() {
        let is_pair = at < old.len() && to < new.len() && best[at][to] == both(&best, at, to);
        let is_gone = to == new.len() || at < old.len() && best[at][to] == best[at + 1][to];
        let pair = if is_pair {
            (Some(old[at]), Some(new[to]))
        } else if is_gone {
            (Some(old[at]), None)
        } else {
            (None, Some(new[to]))
        };
        at += usize::from(pair.0.is_some());
        to += usize::from(pair.1.is_some());
        pairs.push(pair);
    }
    pairs
}

fn split(versions: &str) -> Vec<&str> {
    let mut all: Vec<&str> = versions.split(", ").filter(|version| !version.is_empty()).collect();
    all.sort_by(|one, other| match index::compare(other, one) {
        Ordering::Equal => other.cmp(one),
        order => order,
    });
    all
}

/// Several versions in the room of one.
fn counted(versions: &str) -> String {
    match split(versions).len() {
        0 | 1 => versions.to_string(),
        count => words::count(count, "version"),
    }
}

/// What a row says for before and after. A word stands where there is nothing.
fn sides(change: &Change) -> (String, String) {
    match change.kind {
        Kind::Added => ("new".into(), counted(&change.after)),
        Kind::Removed => (counted(&change.before), "removed".into()),
        _ => (counted(&change.before), counted(&change.after)),
    }
}

/// What all rows of a list have in common, so that they line up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Columns {
    /// Letters of what was before and of what comes after.
    before: usize,
    after: usize,
    /// Whether there is room for an arrow. Most lists have nothing to open.
    opens: bool,
}

/// `others` are rows without a package.
pub fn columns(changes: &[Change], others: impl Iterator<Item = (String, String)>) -> Columns {
    let (before, after): (Vec<_>, Vec<_>) = changes.iter().map(sides).chain(others).unzip();
    let wide = |all: &[String]| {
        // A number of versions is never cut.
        let counts = all.iter().filter(|text| text.ends_with(" versions")).map(String::len);
        usual(all.iter().map(String::as_str)).max(counts.max().unwrap_or(0))
    };
    let opens = changes.iter().any(|change| change.kind != Kind::Rebuilt && pairs(change).len() > 1);
    Columns { before: wide(&before), after: wide(&after), opens }
}

/// The widgets of a row: an arrow, a sign, a name, and what was before and what comes after.
pub struct Line {
    pub widget: gtk::Box,
    pub name: gtk::Label,
    turn: Arrow,
    sign: gtk::Label,
    before: gtk::Label,
    arrow: gtk::Label,
    after: gtk::Label,
    columns: Rc<Cell<Columns>>,
}

impl Line {
    pub fn new(columns: &Rc<Cell<Columns>>) -> Self {
        let widget = gtk::Box::builder()
            .spacing(px(10.0))
            .css_classes(["diff"])
            .accessible_role(gtk::AccessibleRole::ListItem)
            .build();
        let (turn, sign, name) = (Arrow::new(), label("", &["mono", "sign"]), label("", &[]));
        name.set_hexpand(true);
        let arrow = label("", &["mono", "quiet"]);
        arrow.set_width_chars(1);
        let [before, after] = [["mono", "quiet"], ["mono", "after"]].map(|classes| label("", &classes));
        for version in [&before, &after] {
            version.set_ellipsize(EllipsizeMode::Middle);
        }
        widget.append(&turn.0);
        for part in [&sign, &name, &before, &arrow, &after] {
            widget.append(part);
        }
        Self { widget, name, turn, sign, before, arrow, after, columns: Rc::clone(columns) }
    }

    pub fn show(&self, entry: &Entry) {
        let change = &entry.change;
        let (before, after) = sides(change);
        self.write(Some(change.kind), if entry.is_below { "" } else { &change.name }, &before, &after);
        self.turn.show(entry.opens);
        if entry.opens.is_some() {
            // How many there are says nothing about what is new, so no part of it is lit.
            self.after.set_text(&after);
        }
        if entry.is_below {
            // There is no name that needs the room, and somebody has asked for exactly this.
            for version in [&self.before, &self.after] {
                version.set_max_width_chars(-1);
            }
        }
        let is_part = !change.is_chosen && !entry.is_below;
        set_class(&self.name, "dim", is_part);
        self.name.set_tooltip_text(is_part.then_some("A part of other packages"));
    }

    /// A row about something else than a package. Without a kind, it is no change either.
    pub fn write(&self, kind: Option<Kind>, name: &str, before: &str, after: &str) {
        for each in [Kind::Added, Kind::Removed, Kind::Updated, Kind::Rebuilt] {
            set_class(&self.widget, sign(each).class, kind == Some(each));
        }
        let (sign, columns) = (kind.map(sign), self.columns.get());
        self.turn.show(None);
        self.turn.0.set_visible(columns.opens);
        set_text(&self.sign, sign.as_ref().map_or("", |sign| sign.letter));
        self.sign.set_tooltip_text(sign.map(|sign| sign.word));
        set_text(&self.name, name);
        set_class(&self.name, "dim", false);
        self.name.set_tooltip_text(None);
        set_text(&self.before, before);
        let is_change = matches!(kind, Some(Kind::Updated | Kind::Rebuilt)) && !before.is_empty();
        set_text(&self.arrow, if is_change { "→" } else { "" });
        if is_change {
            self.after.set_markup(&newer(before, after));
        } else {
            set_text(&self.after, after);
        }
        let sides = [(&self.before, before, columns.before), (&self.after, after, columns.after)];
        for (text, version, width) in sides {
            text.set_width_chars(width as i32);
            text.set_max_width_chars(width as i32);
            text.set_tooltip_text((version.chars().count() > width).then_some(version));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(kind: Kind, before: &str, after: &str) -> Change {
        let (before, after) = (before.into(), after.into());
        Change { name: "gtk".into(), kind, before, after, growth: 0, is_chosen: true }
    }

    fn said(before: &str, after: &str) -> String {
        let change = change(Kind::Updated, before, after);
        let say = |(old, new): (Option<&str>, Option<&str>)| {
            format!("{}>{}", old.unwrap_or_default(), new.unwrap_or_default())
        };
        pairs(&change).into_iter().map(say).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn versions_find_their_next_one() {
        assert_eq!(said("3.24.51, 4.22.4", "3.24.52, 4.24.1"), "4.22.4>4.24.1 3.24.51>3.24.52");
        assert_eq!(said("4.22.4", "3.24.52, 4.24.1"), "4.22.4>4.24.1 >3.24.52");
        assert_eq!(said("3.24.51", "3.24.52, 4.24.1"), ">4.24.1 3.24.51>3.24.52");
        assert_eq!(said("2.41.0, 3.24.51, 4.22.4", "4.24.1"), "4.22.4>4.24.1 3.24.51> 2.41.0>");
        // By number and not by letter.
        assert_eq!(said("9.1, 10.1", "9.2, 10.2"), "10.1>10.2 9.1>9.2");
        assert_eq!(
            (said("1.0", "1.1"), said("", "1.1"), said("", "")),
            ("1.0>1.1".into(), ">1.1".into(), String::new())
        );
    }

    #[test]
    fn a_package_opens_into_its_versions() {
        let gtk = change(Kind::Updated, "3.24.51, 4.22.4", "4.24.1");
        let (closed, open) = (BTreeSet::new(), BTreeSet::from(["gtk".to_string()]));
        let rows = unfold(&gtk, &closed);
        assert_eq!((rows.len(), rows[0].opens), (1, Some(false)));
        let rows = unfold(&gtk, &open);
        let seen: Vec<_> = rows.iter().map(|row| (row.opens, row.is_below, row.change.kind)).collect();
        assert_eq!(
            seen,
            [(Some(true), false, Kind::Updated), (None, true, Kind::Updated), (None, true, Kind::Removed)]
        );
        let keys: BTreeSet<_> = rows.iter().map(|row| &row.key).collect();
        assert_eq!(keys.len(), rows.len());
        // One version has nothing to open, whatever was open before.
        assert_eq!(unfold(&change(Kind::Updated, "1", "2"), &open).len(), 1);
        assert_eq!(unfold(&change(Kind::Updated, "1", "2"), &open)[0].opens, None);
    }

    #[test]
    fn many_versions_take_the_room_of_one() {
        let said = |kind, before, after| sides(&change(kind, before, after));
        assert_eq!(said(Kind::Updated, "1, 2", "3"), ("2 versions".into(), "3".into()));
        assert_eq!(said(Kind::Added, "", "1, 2, 3"), ("new".into(), "3 versions".into()));
        assert_eq!(said(Kind::Removed, "1", ""), ("1".into(), "removed".into()));
    }

    #[test]
    fn columns_fit_nearly_all_versions() {
        let wide = |list: &[Change]| {
            let columns = columns(list, std::iter::empty());
            (columns.before, columns.after, columns.opens)
        };
        let mut list: Vec<Change> = (0..20).map(|_| change(Kind::Updated, "1.0", "1.12.3-rc4")).collect();
        list.push(change(Kind::Updated, "0-unstable-2026-12-01", "0-unstable-2026-12-24"));
        assert_eq!(wide(&list), (8, 10, false));
        // Even a single one, because "2 vers…" says nothing.
        list.push(change(Kind::Updated, "1, 2", "3"));
        assert_eq!(wide(&list), (10, 10, true));
        assert_eq!(columns(&[], std::iter::once(("a".into(), "a revision".into()))).after, 10);
    }
}
