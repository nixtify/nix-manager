//! The step that looks up where the new system comes from: every source with its old and its new revision, and what of
//! it is here already.

use gtk::prelude::*;

use super::{
    super::{
        drawings::Blocks,
        pane::Pane,
        widgets::{label, set_text},
        words,
    },
    names::{Entry, Names},
    numbers::{Head, THICK},
};
use crate::engine::live::{Doing, Line, State, Step};

pub struct Sources {
    head: Head,
    blocks: Blocks,
    pane: Pane,
    speed: gtk::Label,
    names: Names,
}

impl Sources {
    pub fn new(whole: &gtk::Box) -> Self {
        let (head, blocks) = (Head::new("00 / 00"), Blocks::new(THICK));
        let (pane, names) = (Pane::new("Sources"), Names::table());
        let speed = label("", &["mono", "quiet"]);
        pane.set_aside(&speed);
        pane.add_row(&names);
        // Without an update there are no sources to talk about.
        pane.set_visible(false);
        blocks.area.set_visible(false);
        for part in [head.row.upcast_ref::<gtk::Widget>(), blocks.area.upcast_ref(), pane.upcast_ref()] {
            whole.append(part);
        }
        Self { head, blocks, pane, speed, names }
    }

    pub fn show(&self, state: &State, step: &Step, reads: bool) {
        self.blocks.show(state.step_fraction().unwrap_or(0.0));
        let has_sources = !step.lines.is_empty();
        if !reads && has_sources == self.pane.get_visible() {
            return;
        }
        self.pane.set_visible(has_sources);
        self.blocks.area.set_visible(has_sources);
        self.names.set_rows(step.lines.len());
        self.names.show(step.lines.iter().map(entry).collect());
        let here = step.lines.iter().filter(|line| line.doing == Doing::Done).count();
        let second = match state.received {
            0 => String::new(),
            bytes => format!("{} so far", words::size(bytes)),
        };
        if has_sources {
            let number = format!("{here} / {}", step.lines.len());
            self.head.show(&number, "sources are here", &second, state.pause());
        } else {
            self.head.show("", &state.now, &second, state.pause());
        }
        set_text(&self.speed, state.speed().map(words::rate).as_deref().unwrap_or_default());
    }
}

fn entry(line: &Line) -> Entry {
    // The new revision is unknown until its source is here.
    let is_open = matches!(line.doing, Doing::Downloading | Doing::Unpacking | Doing::Copying);
    let after = line.detail.split_once(" → ").map_or(&*line.detail, |(_, after)| after);
    let doing = match line.doing {
        Doing::Nothing => "Waits",
        Doing::Downloading => "Downloading",
        Doing::Unpacking => "Unpacking",
        Doing::Copying => "Copying",
        Doing::Done => "Here",
    };
    Entry {
        open: if is_open { after.chars().count() } else { 0 },
        ..Entry::new(&line.name, &line.detail, doing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_revision_is_open_until_it_is_here() {
        let line = |doing| Line { name: "nixpkgs".into(), detail: "3b2b28e → 693ebc6".into(), doing };
        let words = |doing| {
            let entry = entry(&line(doing));
            (entry.open, entry.about)
        };
        assert_eq!(words(Doing::Copying), (7, "Copying".into()));
        assert_eq!(words(Doing::Done), (0, "Here".into()));
        assert_eq!(words(Doing::Nothing), (0, "Waits".into()));
    }
}
