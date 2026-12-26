//! One line in a list of names: what it says, how it comes into its place, and how it is written.

use std::{
    cell::{Cell, RefCell},
    time::Instant,
};

use super::{
    super::{
        logo::decoded,
        look,
        motion::Spring,
        style::CAPTION,
        widgets::{px, pxf},
    },
    arrival::Entrance,
    flow::{Calm, Flow},
    pen::{self, APART, Kept, Melt, Pen, Size, picture},
    phrase::QUICK,
};
use crate::engine::nixlog::figure;

/// Height of a row.
pub const LINE: f32 = 26.0;
/// How long a name needs until all of its letters are found, in seconds, and how long each letter is another one.
pub const DECODES: f64 = 0.45;
pub const TURN: f64 = 0.06;
/// How much light is on what is said about a name.
pub const BESIDE: f32 = 0.8;
/// How soft the springs are that move rows to another place. Every row is a little slower than the one above it, so that
/// they follow each other.
const PULL: f64 = 240.0;
const SLOWER: f64 = 0.03;
const BOUNCE: f64 = 0.2;
/// As a part of a row, this is less than half a pixel.
const NEAR: f64 = 0.015;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub name: String,
    /// Stands behind the name.
    pub detail: String,
    /// This much at the end of the detail is not known yet, in letters.
    pub open: usize,
    /// Stands at the right edge.
    pub about: String,
    /// A number that runs, in the place of `about`.
    pub count: Option<usize>,
}

impl Entry {
    pub fn new(name: impl Into<String>, detail: impl Into<String>, about: impl Into<String>) -> Self {
        Self { name: name.into(), detail: detail.into(), about: about.into(), ..Self::default() }
    }

    pub fn counted(name: impl Into<String>, detail: impl Into<String>, count: usize) -> Self {
        Self { count: Some(count), ..Self::new(name, detail, "") }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Form {
    #[default]
    List,
    /// What everybody knows, so no letter has to look for its place.
    Plain,
    /// All details begin at the same place.
    Table,
    /// What is done, the newest at the top.
    Stack,
}

/// Everything that a row has to know to write itself.
pub struct Sheet<'a> {
    pub form: Form,
    pub pen: &'a Pen,
    pub width: f32,
    /// How wide the names in a table are.
    pub column: f32,
}

pub struct Row {
    pub entry: Entry,
    pub entrance: Entrance,
    /// Counted in rows.
    pub place: Spring,
    /// How much of its letters is known, and how much of those at the end of the detail that were open for longer.
    known: Cell<f64>,
    tail: Cell<(usize, f64)>,
    /// How long the letters that look for their place have been the same.
    stood: Cell<f64>,
    count: Flow,
    about: RefCell<String>,
    written: Cell<Option<Instant>>,
    calm: Calm,
    melt: Melt,
    kept: Kept,
}

impl Row {
    /// `waits` is in seconds, and `place` is where it comes in.
    pub fn new(entry: Entry, form: Form, waits: f64, place: f64) -> Self {
        let row = Self {
            entrance: Entrance::after(waits),
            place: Spring::default(),
            known: Cell::new(f64::from(u8::from(form == Form::Plain))),
            tail: Cell::new((entry.open, 0.0)),
            stood: Cell::default(),
            count: Flow::new(0.5),
            about: RefCell::default(),
            written: Cell::default(),
            calm: Calm::default(),
            melt: Melt::default(),
            kept: Kept::default(),
            entry,
        };
        row.place.jump(place);
        row.count.jump(row.entry.count.unwrap_or_default() as f64);
        row.write();
        // What it says now can be read for a while.
        row.calm.is_due(Instant::now());
        row
    }

    /// Ends everything that is on its way, at this place.
    pub fn settle(&self, place: f64) {
        self.entrance.end();
        self.place.jump(place);
        self.known.set(1.0);
        self.tail.set((0, 1.0));
        self.count.arrive();
        self.melt.end();
        self.write();
        self.kept.forget();
    }

    pub fn forget(&self) {
        self.kept.forget();
    }

    /// Takes over what is new about the same thing. What only says where something is right now waits until the last
    /// one could be read.
    pub fn tell(&mut self, mut entry: Entry, sheet: &Sheet, now: Instant) {
        if entry.detail != self.entry.detail && entry.open == 0 && !self.calm.is_due(now) {
            entry.detail.clone_from(&self.entry.detail);
        }
        if let Some(count) = entry.count {
            self.count.aim(count as f64);
        }
        if entry.open > 0 {
            self.tail.set((entry.open, 0.0));
        }
        let is_like = (&entry.name, &entry.detail, &entry.about)
            == (&self.entry.name, &self.entry.detail, &self.entry.about);
        if !is_like {
            self.melt.begin(picture(|snapshot| sheet.write(snapshot, self)));
            self.kept.forget();
        }
        self.entry = entry;
        self.write();
    }

    /// Writes down what stands at the right, and says whether it is something else.
    fn write(&self) -> bool {
        let count = |_| figure(self.count.at() as usize);
        let about = self.entry.count.map_or_else(|| self.entry.about.clone(), count);
        let is_other = *self.about.borrow() != about;
        if is_other {
            self.about.replace(about);
            self.written.set(Some(Instant::now()));
            self.kept.forget();
        }
        is_other
    }

    /// Moves on by some seconds, to a place among the others. Says whether it looks different now, and whether it still
    /// moves.
    pub fn step(&self, seconds: f64, place: usize, now: Instant) -> (bool, bool) {
        let goal = place as f64;
        let mut moves = !self.entrance.is_over() || self.place.at() != goal;
        self.entrance.step(seconds);
        self.place.step(goal, seconds, PULL / (1.0 + SLOWER * goal), BOUNCE);
        if self.place.is_near(goal, NEAR) {
            self.place.jump(goal);
        }
        moves |= self.melt.step(seconds);
        let is_new = self.look_for_letters(seconds);
        let runs = self.count.step(seconds);
        let is_due = self.written.get().is_none_or(|written| now - written >= QUICK);
        let is_other = is_due && self.write();
        let (_, found) = self.tail.get();
        (moves || is_new || is_other, moves || runs || self.known.get() < 1.0 || found < 1.0 || !is_due)
    }

    /// Letters that are not known yet are other ones now and then. Says whether they are now.
    fn look_for_letters(&self, seconds: f64) -> bool {
        let (known, (open, found)) = (self.known.get(), self.tail.get());
        if known >= 1.0 && found >= 1.0 || self.entrance.light() == 0.0 {
            return false;
        }
        let part = seconds / DECODES;
        self.known.set((known + part).min(1.0));
        if self.entry.open == 0 {
            self.tail.set((open, (found + part).min(1.0)));
        }
        let stood = self.stood.get() + seconds;
        let is_turn = stood >= TURN || self.known.get() == 1.0 && known < 1.0;
        self.stood.set(if is_turn { 0.0 } else { stood });
        if is_turn {
            self.kept.forget();
        }
        is_turn
    }

    pub fn show(&self, sheet: &Sheet, snapshot: &gtk::Snapshot) {
        self.melt.show(snapshot, |snapshot| self.kept.show(snapshot, |snapshot| sheet.write(snapshot, self)));
    }

    /// The name and the detail, as far as they are known.
    fn letters(&self) -> (String, String) {
        let known = self.known.get();
        let spell = |text: &str| if known < 1.0 { decoded(text, known) } else { text.to_string() };
        let detail = match self.tail.get() {
            (open @ 1.., found) if found < 1.0 => unfinished(&self.entry.detail, open, found),
            _ => spell(&self.entry.detail),
        };
        (spell(&self.entry.name), detail)
    }
}

impl Sheet<'_> {
    pub fn write(&self, snapshot: &gtk::Snapshot, row: &Row) {
        let (palette, line, apart) = (&look().palette, px(LINE) as f32, px(APART) as f32);
        let tall = self.pen.measure(Size::Name, "0").1;
        let y = ((line - tall) / 2.0).round();
        let is_stack = self.form == Form::Stack;
        let (name_color, quiet) = (
            if is_stack { palette.on_surface_variant } else { palette.on_surface },
            palette.on_surface_variant.rgba(BESIDE),
        );
        let mut end = self.width;
        if is_stack {
            let side = pxf(CAPTION).round();
            end -= side;
            pen::check(snapshot, (end, y + ((tall - side) / 2.0).round()), side, &quiet);
            end -= apart;
        }
        let about = row.about.borrow();
        if !about.is_empty() {
            let (wide, _) = self.pen.measure(Size::Small, &about);
            end -= wide;
            let color = if is_stack { quiet } else { palette.on_surface_variant.rgba(1.0) };
            self.pen.write(snapshot, Size::Small, &about, (end, y), wide + 1.0, color);
            end -= apart;
        }
        let (name, detail) = row.letters();
        let is_table = self.form == Form::Table;
        let room = if is_table { self.column + 1.0 } else { end };
        let taken = self.pen.write(snapshot, Size::Name, &name, (0.0, y), room, name_color.rgba(1.0));
        let start = match self.form {
            Form::Table => self.column + 2.0 * apart,
            Form::Stack => taken + apart,
            _ => taken + 2.0 * apart,
        };
        if !detail.is_empty() && end - start > line {
            self.pen.write(snapshot, Size::Small, &detail, (start, y), end - start, quiet);
        }
    }
}

/// The last letters are still looking for their place, all but a part of them.
fn unfinished(text: &str, open: usize, found: f64) -> String {
    let known = text.chars().count().saturating_sub(open);
    let at = text.char_indices().nth(known).map_or(text.len(), |(at, _)| at);
    format!("{}{}", &text[..at], decoded(&text[at..], found))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_end_is_open() {
        let text = unfinished("3b2b28e → 693ebc6", 7, 0.0);
        assert!(text.starts_with("3b2b28e → "));
        assert_eq!(text.chars().count(), 17);
        assert_eq!(unfinished("ab", 5, 0.0).len(), 2);
        assert_eq!((unfinished("ab", 0, 0.0), unfinished("ab", 2, 1.0)), ("ab".into(), "ab".into()));
    }

    #[test]
    fn a_row_comes_with_its_letters_and_ends_exactly() {
        let row = Row::new(Entry::counted("Packages", "tk/generic.nix", 1554), Form::Table, 0.05, 2.0);
        let start = Instant::now();
        assert_eq!(row.step(0.04, 2, start), (true, true));
        assert_eq!((row.entrance.light(), row.known.get()), (0.0, 0.0));
        for _ in 0..90 {
            row.step(1.0 / 60.0, 2, start + QUICK);
        }
        assert_eq!(row.step(1.0 / 60.0, 2, start + QUICK), (false, false));
        assert_eq!(row.letters(), ("Packages".into(), "tk/generic.nix".into()));
        assert_eq!(*row.about.borrow(), "1,554");
    }

    #[test]
    fn letters_that_are_open_are_found_when_they_are_known() {
        let entry = |open| Entry { open, ..Entry::new("nixpkgs", "3b2b28e → 693ebc6", "Copying") };
        let mut row = Row::new(entry(7), Form::Table, 0.0, 0.0);
        let now = Instant::now();
        for _ in 0..90 {
            row.step(1.0 / 60.0, 0, now + QUICK);
        }
        assert!(row.step(0.01, 0, now + QUICK).1 && !row.letters().1.ends_with("693ebc6"));
        row.entry = entry(0);
        for _ in 0..40 {
            row.step(1.0 / 60.0, 0, now + QUICK);
        }
        assert!(row.letters().1.ends_with("693ebc6"));
    }
}
