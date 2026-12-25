//! The step that looks up where the new system comes from: every source with its old and its new revision, and what of
//! it is here already.

use gtk::prelude::*;

use super::{
    drawings::Blocks,
    logo::decoded,
    look,
    numbers::{Head, THICK},
    pane::Pane,
    widgets::{column, fixed, line, set_class, set_text},
    words,
};
use crate::engine::live::{Doing, Line, State, Step};

pub struct Sources {
    head: Head,
    blocks: Blocks,
    pane: Pane,
    count: gtk::Label,
    list: gtk::Box,
    rows: std::cell::RefCell<Vec<Row>>,
}

/// One source. Nothing in it moves while it says something else.
struct Row {
    whole: gtk::Box,
    name: gtk::Inscription,
    revision: gtk::Inscription,
    doing: gtk::Inscription,
}

impl Sources {
    pub fn new(whole: &gtk::Box) -> Self {
        let (head, blocks) = (Head::new("00 / 00"), Blocks::new(THICK));
        let (pane, list) = (Pane::new("Sources"), column(10.0));
        let count = super::widgets::label("", &["mono", "quiet"]);
        pane.set_aside(&count);
        pane.set_content(&list);
        pane.set_vexpand(true);
        for part in [head.row.upcast_ref::<gtk::Widget>(), blocks.area.upcast_ref(), pane.upcast_ref()] {
            whole.append(part);
        }
        Self { head, blocks, pane, count, list, rows: Default::default() }
    }

    pub fn show(&self, state: &State, step: &Step, reads: bool) {
        self.blocks.show(state.step_fraction().unwrap_or(0.0));
        let mut rows = self.rows.borrow_mut();
        while rows.len() < step.lines.len() {
            let row = Row::new();
            self.list.append(&row.whole);
            rows.push(row);
        }
        self.pane.set_visible(!rows.is_empty());
        for (row, line) in rows.iter().zip(&step.lines) {
            row.show(line);
        }
        if !reads {
            return;
        }
        let here = step.lines.iter().filter(|line| line.doing == Doing::Done).count();
        let second = match state.received {
            0 => String::new(),
            bytes => format!("{} so far", words::size(bytes)),
        };
        if step.lines.is_empty() {
            self.head.show("", &state.now, &second, state.pause());
        } else {
            self.head.show(&format!("{here} / {}", step.lines.len()), "sources are here", &second, state.pause());
        }
        set_text(&self.count, state.speed().map(words::rate).as_deref().unwrap_or_default());
    }
}

impl Row {
    fn new() -> Self {
        let whole = line(16.0);
        let (name, revision, doing) =
            (fixed(10, &[]), fixed(18, &["mono", "quiet"]), fixed(11, &["caption"]));
        name.set_hexpand(true);
        for part in [&revision, &doing] {
            part.set_xalign(1.0);
        }
        for part in [&name, &revision, &doing] {
            whole.append(part);
        }
        Self { whole, name, revision, doing }
    }

    fn show(&self, line: &Line) {
        self.name.set_text(Some(&line.name));
        let (before, after) = line.detail.split_once(" → ").unwrap_or(("", &line.detail));
        // The new revision is unknown until its source is here.
        let is_open = matches!(line.doing, Doing::Downloading | Doing::Unpacking | Doing::Copying);
        let after = if is_open && look().animations { decoded(after, 0.0) } else { after.to_string() };
        let both = if before.is_empty() { after } else { format!("{before} → {after}") };
        self.revision.set_text(Some(&both));
        self.doing.set_text(Some(match line.doing {
            Doing::Nothing => "Waits",
            Doing::Downloading => "Downloading",
            Doing::Unpacking => "Unpacking",
            Doing::Copying => "Copying",
            Doing::Done => "Here",
        }));
        set_class(&self.doing, "good", line.doing == Doing::Done);
    }
}
