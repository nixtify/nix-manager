//! What a job says in numbers. Each has a place of its own that fits the longest one, so nothing moves while they change,
//! and all of them change together, at most once in a second.

use std::{
    cell::Cell,
    time::{Duration, Instant},
};

use gtk::{Align, prelude::*};

use super::super::widgets::{column, fixed, line};

/// Numbers that change more often than this cannot be read.
const CALM: Duration = Duration::from_secs(1);
/// How thick the bar of blocks below them is.
pub const THICK: f32 = 14.0;

/// The one number that matters, with two lines of words beside it. Every part has its place, whatever it says.
pub struct Head {
    pub row: gtk::Box,
    number: gtk::Inscription,
    first: gtk::Inscription,
    second: gtk::Inscription,
}

impl Head {
    /// `widest` is the longest number that will stand there.
    pub fn new(widest: &str) -> Self {
        let row = line(18.0);
        let number = fixed(widest.chars().count(), &["percent"]);
        let words = column(1.0);
        words.set_valign(Align::Center);
        let (first, second) = (fixed(24, &["heading"]), fixed(24, &["dim", "version"]));
        // For whoever looks whether something moves, see `places.rs`.
        for (part, name) in [(&number, "job number"), (&first, "job first"), (&second, "job second")] {
            part.set_widget_name(name);
        }
        for part in [&first, &second] {
            part.set_hexpand(true);
            words.append(part);
        }
        row.append(&number);
        row.append(&words);
        Self { row, number, first, second }
    }

    /// Makes room for a number that can become as long as this one.
    pub fn expect(&self, widest: &str) {
        let letters = widest.chars().count() as u32;
        self.number.set_nat_chars(letters.max(self.number.nat_chars()));
    }

    /// What is in the way of a job takes the place of the second line, see `State::pause`.
    pub fn show(&self, number: &str, first: &str, second: &str, pause: Option<String>) {
        self.number.set_visible(!number.is_empty());
        self.number.set_text(Some(number));
        self.first.set_text(Some(first));
        self.second.set_text(Some(pause.as_deref().unwrap_or(second)));
        // Beside a number there is always room for two lines, so that nothing moves when there is more to say.
        self.second.set_visible(!number.is_empty() || !second.is_empty() || pause.is_some());
        // It can be longer than the line.
        self.second.set_tooltip_text(pause.as_deref());
    }
}

pub fn percent(part: f64) -> String {
    format!("{} %", (part * 100.0).floor())
}

/// A number, how many letters it will have at most, and what it counts.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub number: String,
    pub widest: usize,
    pub name: &'static str,
}

impl Figure {
    /// "858 / 1,200", with room for "1,200 / 1,200".
    pub fn part(done: &str, all: &str, name: &'static str) -> Self {
        let alone = all.split(' ').next().unwrap_or(all);
        let widest = format!("{alone} / {all}").chars().count();
        Self { number: format!("{done} / {all}"), widest, name }
    }
}

/// Numbers with a name below them, side by side, each in a place of its own.
pub struct Figures {
    pub row: gtk::Box,
    pairs: [(gtk::Inscription, gtk::Inscription); 3],
}

impl Figures {
    pub fn new() -> Self {
        let row = line(16.0);
        let pairs = [0; 3].map(|_| {
            let pair = column(0.0);
            pair.set_hexpand(true);
            let (number, name) = (fixed(0, &["figure"]), fixed(0, &["caption"]));
            pair.append(&number);
            pair.append(&name);
            pair.set_widget_name("job figure");
            row.append(&pair);
            (number, name)
        });
        Self { row, pairs }
    }

    pub fn show(&self, figures: &[Figure]) {
        for (at, (number, name)) in self.pairs.iter().enumerate() {
            let figure = figures.get(at);
            if let Some(pair) = number.parent() {
                pair.set_visible(figure.is_some());
            }
            let Some(figure) = figure else { continue };
            number.set_nat_chars(figure.widest as u32);
            number.set_text(Some(&figure.number));
            name.set_text(Some(figure.name));
        }
    }
}

/// Says when it is time to change what people read. Between two of these moments only drawings move.
#[derive(Default)]
pub struct Beat(Cell<Option<Instant>>);

impl Beat {
    /// Whether it is time again. Something that is new counts at once.
    pub fn is_due(&self, is_new: bool) -> bool {
        let is_due = is_new || self.0.get().is_none_or(|last| last.elapsed() >= CALM);
        if is_due {
            self.0.set(Some(Instant::now()));
        }
        is_due
    }
}
