//! What is done, so that nobody has to ask. The number of it stands beside the title, and the last of it below.

use std::{cell::Cell, cmp::Reverse, time::Instant};

use gtk::prelude::*;

use super::{
    super::{pane::Pane, words},
    names::{Entry, Names},
    phrase::{Phrase, Words},
};
use crate::engine::live::{Item, ItemKind, ItemState, State};

/// So many of what was done before anybody looked are there at once.
const BEFORE: usize = 40;

pub struct Latest {
    pub pane: Pane,
    count: Phrase,
    names: Names,
    /// When the last package that was looked at was done.
    seen: Cell<Option<Instant>>,
}

impl Latest {
    pub fn new() -> Self {
        let (pane, names, count) = (Pane::new("Done"), Names::stack(), Phrase::hugging(&["mono", "quiet"]));
        pane.set_aside(&count);
        pane.add_row(&names);
        pane.set_vexpand(true);
        Self { pane, count, names, seen: Cell::default() }
    }

    /// The largest of what is new comes in, as many as can be read. The others are only counted.
    pub fn show(&self, state: &State) {
        let done = || state.items.iter().filter(|item| item.state == ItemState::Done);
        self.count.say(Words::count(done().count()));
        let seen = self.seen.replace(done().filter_map(|item| item.ended).max());
        let new: Vec<&Item> = done().filter(|item| item.ended > seen).collect();
        let most = self.names.free();
        if seen.is_none() && new.len() > most {
            self.names.show(largest(new, BEFORE).into_iter().map(entry).collect());
        } else {
            self.names.bring(largest(new, most).into_iter().rev().map(entry).collect());
        }
    }

    /// Nobody will ask it again.
    pub fn settle(&self) {
        self.count.settle();
        self.names.settle();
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
