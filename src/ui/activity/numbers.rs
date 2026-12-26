//! What a job says in numbers. Each has a place of its own that fits the longest one, so nothing around it moves while
//! it runs.

use std::{cell::Cell, rc::Rc, time::Instant};

use gtk::{Align, prelude::*};

use super::{
    super::{
        drawings::Blocks,
        motion::{self, Motor},
        widgets::{column, fixed, line},
    },
    flow::{Calm, Flow},
    phrase::{Form, Phrase, Words},
};

/// How thick the bar of blocks is.
const THICK: f32 = 14.0;

/// The one number that matters, with two lines of words beside it. Every part has its place, whatever it says.
pub struct Head {
    pub row: gtk::Box,
    number: Phrase,
    first: Phrase,
    second: Phrase,
    /// Whether the second line says what is in the way.
    is_paused: Cell<bool>,
}

impl Head {
    /// `widest` is the longest number that will stand there.
    pub fn new(widest: &str) -> Self {
        let row = line(18.0);
        let number = Phrase::new(widest.chars().count(), &["percent"]);
        let words = column(1.0);
        words.set_valign(Align::Center);
        let (first, second) = (Phrase::new(24, &["heading"]), Phrase::new(24, &["dim", "version"]));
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
        Self { row, number, first, second, is_paused: Cell::default() }
    }

    /// Makes room for a number that can become as long as this one.
    pub fn expect(&self, widest: &str) {
        self.number.expect(widest.chars().count());
    }

    /// What is in the way of a job takes the place of the second line, see `State::pause`.
    pub fn show(&self, number: Words, first: Words, second: Words, pause: Option<String>) {
        self.number.set_visible(!number.is_empty());
        // Beside a number there is always room for two lines, so that nothing moves when there is more to say.
        self.second.set_visible(!number.is_empty() || !second.is_empty() || pause.is_some());
        // It can be longer than the line.
        self.second.set_tooltip_text(pause.as_deref());
        if self.is_paused.replace(pause.is_some()) != pause.is_some() {
            self.second.hurry();
        }
        if !self.number.runs_to(&number) {
            // It is about something else now, so all parts of it are.
            self.parts().into_iter().for_each(Phrase::hurry);
        }
        self.number.say(number);
        self.first.say(first);
        self.second.say(pause.map_or(second, Words::from));
    }

    fn parts(&self) -> [&Phrase; 3] {
        [&self.number, &self.first, &self.second]
    }

    pub fn settle(&self) {
        self.parts().into_iter().for_each(Phrase::settle);
    }
}

pub fn percent(part: f64) -> Words {
    Words::number(part * 100.0, Form::Percent)
}

/// A number, how many letters it will have at most, and what it counts.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub number: Words,
    pub widest: usize,
    pub name: &'static str,
}

impl Figure {
    /// "858 / 1,200", with room for "1,200 / 1,200".
    pub fn part(done: f64, form: Form, name: &'static str) -> Self {
        let all = form.write(0.0).split(" / ").last().unwrap_or_default().to_string();
        let alone = all.split(' ').next().unwrap_or(&all);
        let widest = format!("{alone} / {all}").chars().count();
        Self { number: Words::number(done, form), widest, name }
    }
}

/// Numbers with a name below them, side by side, each in a place of its own.
pub struct Figures {
    pub row: gtk::Box,
    pairs: [(Phrase, gtk::Inscription); 3],
}

impl Figures {
    pub fn new() -> Self {
        let row = line(16.0);
        let pairs = [0; 3].map(|_| {
            let pair = column(0.0);
            pair.set_hexpand(true);
            let (number, name) = (Phrase::new(0, &["figure"]), fixed(0, &["caption"]));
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
            number.expect(figure.widest);
            number.say(figure.number.clone());
            name.set_text(Some(figure.name));
        }
    }

    pub fn settle(&self) {
        self.pairs.iter().for_each(|(number, _)| number.settle());
    }
}

/// The bar of blocks below the numbers. It runs like the number that says the same.
pub struct Gauge {
    blocks: Rc<Blocks>,
    part: Rc<Flow>,
    calm: Calm,
    motor: Motor<gtk::DrawingArea>,
}

impl Gauge {
    pub fn new() -> Self {
        let (blocks, part) = (Rc::new(Blocks::new(THICK)), Rc::new(Flow::new(0.0005)));
        let (drawn, runs) = (Rc::downgrade(&blocks), Rc::clone(&part));
        let motor = Motor::new(&blocks.area, move |_, seconds| {
            let moves = runs.step(seconds);
            drawn.upgrade().inspect(|blocks| blocks.show(runs.at()));
            moves
        });
        Self { blocks, part, calm: Calm::default(), motor }
    }

    pub fn area(&self) -> &gtk::DrawingArea {
        &self.blocks.area
    }

    pub fn show(&self, part: f64) {
        if motion::may_play(self.area()) {
            self.part.aim(part);
            self.motor.wake();
        } else if self.calm.is_due(Instant::now()) {
            self.part.jump(part);
            self.blocks.show(part);
        }
    }

    pub fn settle(&self) {
        self.part.arrive();
        self.blocks.show(self.part.at());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_figure_has_room_for_its_end() {
        let figure = |form| Figure::part(0.0, form, "").widest;
        assert_eq!(figure(Form::Of(1200, " / ")), "1,200 / 1,200".len());
        assert_eq!(figure(Form::SizeOf(6_100_000_000, " / ")), "6.1 / 6.1 GB".len());
    }
}
