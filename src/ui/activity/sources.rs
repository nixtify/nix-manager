//! The step that looks up where the new system comes from: every source with its old and its new revision, and what of
//! it is here already.

use gtk::prelude::*;

use super::{
    super::{pane::Pane, words},
    names::{Entry, Names},
    numbers::{Gauge, Head},
    phrase::{Form, Phrase, Words},
};
use crate::engine::live::{Doing, Line, State, Step};

pub struct Sources {
    head: Head,
    gauge: Gauge,
    pane: Pane,
    speed: Phrase,
    names: Names,
}

impl Sources {
    pub fn new(whole: &gtk::Box) -> Self {
        let (head, gauge) = (Head::new("00 / 00"), Gauge::new());
        let (pane, names) = (Pane::new("Sources"), Names::table([]));
        let speed = Phrase::hugging(&["mono", "quiet"]);
        pane.set_aside(&speed);
        pane.add_row(&names);
        // Without an update there are no sources to talk about.
        pane.set_visible(false);
        gauge.area().set_visible(false);
        for part in [head.row.upcast_ref::<gtk::Widget>(), gauge.area().upcast_ref(), pane.upcast_ref()] {
            whole.append(part);
        }
        Self { head, gauge, pane, speed, names }
    }

    pub fn show(&self, state: &State, step: &Step) {
        self.gauge.show(state.step_fraction().unwrap_or(0.0));
        let has_sources = !step.lines.is_empty();
        self.pane.set_visible(has_sources);
        self.gauge.area().set_visible(has_sources);
        self.names.set_rows(step.lines.len());
        self.names.show(step.lines.iter().map(entry).collect());
        let here = step.lines.iter().filter(|line| line.doing == Doing::Done).count();
        let second = match state.received {
            0 => Words::default(),
            bytes => Words::number(bytes as f64, Form::Size).after(" so far"),
        };
        let (number, first) = if has_sources {
            let number = Words::number(here as f64, Form::Of(step.lines.len(), " / "));
            (number, "sources are here".into())
        } else {
            (Words::default(), state.now.clone().into())
        };
        self.head.show(number, first, second, state.pause());
        self.speed.say(state.speed().map(words::rate).unwrap_or_default());
    }

    /// Nobody will ask it again.
    pub fn settle(&self) {
        self.head.settle();
        self.gauge.settle();
        self.names.settle();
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
