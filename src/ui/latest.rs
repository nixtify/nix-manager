//! The last packages that are here, for somebody who wants to see everything.

use super::{
    names::{Entry, Names},
    pane::Pane,
    words,
};
use crate::engine::{
    live::{Item, ItemKind, ItemState, State},
    nixlog::duration,
};

const ROWS: usize = 5;

pub struct Latest {
    pub pane: Pane,
    names: Names,
}

impl Latest {
    pub fn new() -> Self {
        let (pane, names) = (Pane::new("Done"), Names::few(ROWS));
        pane.add_row(&names);
        Self { pane, names }
    }

    pub fn show(&self, state: &State, reads: bool) {
        self.names.beat();
        if !reads {
            return;
        }
        let mut done: Vec<&Item> = state.items.iter().filter(|item| item.state == ItemState::Done).collect();
        done.sort_by_key(|item| std::cmp::Reverse(item.ended));
        let entry = |item: &&Item| {
            let about = match item.kind {
                ItemKind::Build => item.took.map(duration).unwrap_or_default(),
                _ => words::size(item.weight()),
            };
            Entry::new(&item.name, &item.version, about)
        };
        self.names.show(done.iter().take(ROWS).map(entry).collect());
    }
}
