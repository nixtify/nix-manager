//! What is done, so that nobody has to ask. The number of it stands beside the title, and the last of it below.

use std::{cell::Cell, cmp::Reverse, time::Instant};

use gtk::prelude::*;

use super::{
    super::{
        pane::Pane,
        widgets::{label, set_text},
        words,
    },
    names::{Entry, Names},
};
use crate::engine::{
    live::{Item, ItemKind, ItemState, State},
    nixlog::figure,
};

/// More than this at once would be too fast to read. The largest ones come in, and the others are only counted.
const TOGETHER: usize = 3;
/// So many of what was done before anybody looked are there at once.
const BEFORE: usize = 40;

pub struct Latest {
    pub pane: Pane,
    count: gtk::Label,
    names: Names,
    /// When the last package that was looked at was done.
    seen: Cell<Option<Instant>>,
}

impl Latest {
    pub fn new() -> Self {
        let (pane, names, count) = (Pane::new("Done"), Names::stack(), label("", &["mono", "quiet"]));
        pane.set_aside(&count);
        pane.add_row(&names);
        pane.set_vexpand(true);
        Self { pane, count, names, seen: Cell::default() }
    }

    /// Runs together with the counters, so that all of them say the same.
    pub fn show(&self, state: &State) {
        let done = || state.items.iter().filter(|item| item.state == ItemState::Done);
        set_text(&self.count, &figure(done().count()));
        let seen = self.seen.replace(done().filter_map(|item| item.ended).max());
        let new = done().filter(|item| item.ended > seen).collect();
        let most = if seen.is_none() { BEFORE } else { TOGETHER };
        self.names.push(largest(new, most).into_iter().map(entry).collect());
    }
}

/// So many of them, and the newest one first.
fn largest(mut items: Vec<&Item>, most: usize) -> Vec<&Item> {
    if items.len() > most {
        items.select_nth_unstable_by_key(most, |item| Reverse((item.kind == ItemKind::Build, item.weight())));
        items.truncate(most);
    }
    items.sort_by_key(|item| Reverse(item.ended));
    items
}

fn entry(item: &Item) -> Entry {
    let about = match item.kind {
        ItemKind::Build => item.took.map(words::took).unwrap_or_default(),
        _ => words::size(item.weight()),
    };
    Entry::new(item.full_name(), words::version(&item.version), about)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_largest_come_in_and_the_newest_is_on_top() {
        let start = Instant::now();
        let item = |name: &str, kind: ItemKind, size: u64, ended: u64| Item {
            name: name.into(),
            kind,
            size,
            ended: Some(start + Duration::from_secs(ended)),
            ..Item::default()
        };
        let items = [
            item("small", ItemKind::Download, 1, 9),
            item("large", ItemKind::Download, 800, 2),
            item("built", ItemKind::Build, 0, 1),
            item("middle", ItemKind::Download, 60, 3),
        ];
        let names = |most: usize| -> Vec<&str> {
            largest(items.iter().collect(), most).into_iter().map(|item| &*item.name).collect()
        };
        assert_eq!(names(3), ["middle", "large", "built"]);
        assert_eq!(names(9), ["small", "middle", "large", "built"]);
    }
}
