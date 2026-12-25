//! The last packages that are here, for somebody who wants to see everything.

use gtk::prelude::*;

use super::{
    pane::Pane,
    widgets::{column, fixed, line},
    words,
};
use crate::engine::{
    live::{ItemKind, ItemState, State},
    nixlog::duration,
};

const ROWS: usize = 5;

pub struct Latest {
    pub pane: Pane,
    rows: [(gtk::Inscription, gtk::Inscription); ROWS],
}

impl Latest {
    pub fn new() -> Self {
        let pane = Pane::new("Done");
        let list = column(4.0);
        list.add_css_class("content");
        let rows = [0; ROWS].map(|_| {
            let row = line(12.0);
            let (name, about) = (fixed(16, &["dim"]), fixed(9, &["mono", "quiet"]));
            name.set_hexpand(true);
            about.set_xalign(1.0);
            row.append(&name);
            row.append(&about);
            list.append(&row);
            (name, about)
        });
        pane.add_row(&list);
        Self { pane, rows }
    }

    pub fn show(&self, state: &State) {
        let mut done: Vec<_> = state.items.iter().filter(|item| item.state == ItemState::Done).collect();
        done.sort_by_key(|item| std::cmp::Reverse(item.ended));
        for (at, (name, about)) in self.rows.iter().enumerate() {
            let item = done.get(at);
            let words = item.map(|item| format!("{} {}", item.name, item.version));
            name.set_text(words.as_deref().map(str::trim));
            let words = item.map(|item| match item.kind {
                ItemKind::Build => item.took.map(duration).unwrap_or_default(),
                _ => words::size(item.weight()),
            });
            about.set_text(words.as_deref());
        }
    }
}
