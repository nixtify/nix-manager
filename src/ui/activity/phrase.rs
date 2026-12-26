//! A line of text in a place of its own, with at most one number in it. The number runs, and the words around it melt
//! into others now and then, every phrase at its own time.

use std::{
    cell::{Cell, OnceCell, RefCell},
    time::{Duration, Instant},
};

use gtk::{glib, prelude::*, subclass::prelude::*};

use super::{
    super::{motion, motion::Motor, widgets::fixed, words},
    flow::{Calm, Flow},
    pen::{Melt, picture},
};
use crate::engine::nixlog::figure;

/// A number that runs is written this often. More than that nobody can see.
pub const QUICK: Duration = Duration::from_millis(40);

/// How a number is written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Form {
    /// "1,204"
    Count,
    /// "13 %"
    Percent,
    /// "325 / 1,200", with what stands between them.
    Of(usize, &'static str),
    /// "1.2 GB"
    Size,
    /// "0.6 of 2.8 GB", with what stands between them.
    SizeOf(u64, &'static str),
}

impl Form {
    pub fn write(self, at: f64) -> String {
        match self {
            Self::Count => figure(at as usize),
            Self::Percent => format!("{} %", at.floor()),
            Self::Of(all, between) => format!("{}{between}{}", figure(at as usize), figure(all)),
            Self::Size => words::size(at as u64),
            Self::SizeOf(all, between) => words::share(at as u64, all).replacen(" of ", between, 1),
        }
    }

    /// Whether a number can run from one to the other.
    fn is_like(self, other: Self) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }
}

/// What a phrase says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Words {
    before: String,
    number: Option<(f64, Form)>,
    after: String,
}

impl Words {
    pub fn number(at: f64, form: Form) -> Self {
        Self { number: Some((at, form)), ..Self::default() }
    }

    pub fn count(count: usize) -> Self {
        Self::number(count as f64, Form::Count)
    }

    pub fn before(self, text: impl Into<String>) -> Self {
        Self { before: text.into(), ..self }
    }

    pub fn after(self, text: impl Into<String>) -> Self {
        Self { after: text.into(), ..self }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether only the number is another one.
    fn is_like(&self, other: &Self) -> bool {
        (&self.before, &self.after) == (&other.before, &other.after) && self.runs_to(other)
    }

    fn runs_to(&self, other: &Self) -> bool {
        match (self.number, other.number) {
            (Some((_, form)), Some((_, other))) => form.is_like(other),
            (None, None) => true,
            _ => false,
        }
    }

    fn text(&self, at: f64) -> String {
        let number = self.number.map(|(_, form)| form.write(at)).unwrap_or_default();
        format!("{}{number}{}", self.before, self.after)
    }
}

impl<T: Into<String>> From<T> for Words {
    fn from(text: T) -> Self {
        Self { before: text.into(), ..Self::default() }
    }
}

mod imp {
    use super::*;

    pub struct Phrase {
        pub(super) line: OnceCell<gtk::Inscription>,
        /// Whether it is only as wide as its text.
        pub(super) hugs: Cell<bool>,
        pub(super) shown: RefCell<Words>,
        pub(super) number: Flow,
        pub(super) text: RefCell<String>,
        pub(super) written: Cell<Option<Instant>>,
        pub(super) calm: Calm,
        pub(super) melt: Melt,
        pub(super) motor: OnceCell<Motor<super::Phrase>>,
    }

    impl Default for Phrase {
        fn default() -> Self {
            Self {
                line: OnceCell::default(),
                hugs: Cell::default(),
                shown: RefCell::default(),
                number: Flow::new(0.5),
                text: RefCell::default(),
                written: Cell::default(),
                calm: Calm::default(),
                melt: Melt::default(),
                motor: OnceCell::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Phrase {
        const NAME: &'static str = "NixManagerPhrase";
        type Type = super::Phrase;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("phrase");
            class.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for Phrase {
        fn constructed(&self) {
            self.parent_constructed();
            let line = fixed(0, &[]);
            line.set_parent(&*self.obj());
            let _ = self.line.set(line);
            let _ = self.motor.set(Motor::new(&*self.obj(), super::Phrase::move_on));
        }

        fn dispose(&self) {
            if let Some(line) = self.line.get() {
                line.unparent();
            }
        }
    }

    impl WidgetImpl for Phrase {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.melt.show(snapshot, |snapshot| self.obj().draw(snapshot));
        }
    }
}

glib::wrapper! {
    pub struct Phrase(ObjectSubclass<imp::Phrase>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Phrase {
    /// It has room for so many letters whatever it says.
    pub fn new(letters: usize, classes: &[&str]) -> Self {
        let phrase: Self = glib::Object::new();
        classes.iter().for_each(|class| phrase.add_css_class(class));
        phrase.line().set_nat_chars(letters as u32);
        phrase
    }

    /// It is as wide as what it says, and not there at all while it says nothing.
    pub fn hugging(classes: &[&str]) -> Self {
        let phrase = Self::new(0, classes);
        phrase.imp().hugs.set(true);
        phrase.set_visible(false);
        phrase
    }

    fn line(&self) -> &gtk::Inscription {
        self.imp().line.get().expect("it is there from the start")
    }

    /// Makes room for so many letters. It never gets smaller again.
    pub fn expect(&self, letters: usize) {
        let line = self.line();
        if letters as u32 > line.nat_chars() {
            line.set_nat_chars(letters as u32);
        }
    }

    pub fn set_xalign(&self, align: f32) {
        self.line().set_xalign(align);
    }

    /// What it says next is so much more important than what stands there that it does not wait.
    pub fn hurry(&self) {
        self.imp().calm.hurry();
    }

    /// Whether the number that stands there can run to the one in these words.
    pub fn runs_to(&self, words: &Words) -> bool {
        self.imp().shown.borrow().runs_to(words)
    }

    pub fn say(&self, words: impl Into<Words>) {
        let (own, words) = (self.imp(), words.into());
        let shown = own.shown.borrow().clone();
        if words == shown {
            return;
        }
        let (now, plays) = (Instant::now(), motion::may_play(self));
        let is_first = own.written.get().is_none();
        // Where nothing stands, nobody is disturbed.
        let is_open = own.text.borrow().is_empty();
        let is_turn = is_open || !(plays && shown.is_like(&words)) && own.calm.is_due(now);
        let runs = plays && !is_first && shown.runs_to(&words);
        if let Some((at, _)) = words.number {
            match () {
                () if runs => own.number.aim(at),
                () if is_turn => own.number.jump(at),
                () => {}
            }
        }
        if is_turn {
            if plays && !is_first {
                own.melt.begin(picture(|snapshot| self.draw(snapshot)));
            }
            own.shown.replace(words);
            self.write(now);
        } else if runs {
            // The words around it have to wait.
            own.shown.borrow_mut().number = words.number;
        }
        if let Some(motor) = own.motor.get().filter(|_| plays) {
            motor.wake();
        }
    }

    /// Says at once what it was going to say, because nobody will ask it again.
    pub fn settle(&self) {
        let own = self.imp();
        own.number.arrive();
        own.melt.end();
        self.write(Instant::now());
    }

    fn write(&self, now: Instant) {
        let own = self.imp();
        let text = own.shown.borrow().text(own.number.at());
        if *own.text.borrow() == text {
            return;
        }
        let line = self.line();
        line.set_text(Some(&text));
        if own.hugs.get() {
            line.set_nat_chars(text.chars().count() as u32);
            self.set_visible(!text.is_empty());
        }
        own.text.replace(text);
        own.written.set(Some(now));
    }

    fn move_on(&self, seconds: f64) -> bool {
        let (own, now) = (self.imp(), Instant::now());
        let (runs, melts) = (own.number.step(seconds), own.melt.step(seconds));
        if melts {
            self.queue_draw();
        }
        if own.written.get().is_none_or(|written| now - written >= QUICK) {
            self.write(now);
        }
        runs || melts || *own.text.borrow() != own.shown.borrow().text(own.number.at())
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        self.snapshot_child(self.line(), snapshot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_as_people_know_them() {
        let write = |at: f64, form: Form| form.write(at);
        assert_eq!(write(4118.0, Form::Count), "4,118");
        assert_eq!(write(12.9, Form::Percent), "12 %");
        assert_eq!(write(325.7, Form::Of(1200, " / ")), "325 / 1,200");
        assert_eq!(write(0.64e9, Form::SizeOf(2_800_000_000, " of ")), "0.6 of 2.8 GB");
        assert_eq!(write(1.3e9, Form::SizeOf(6_100_000_000, " / ")), "1.3 / 6.1 GB");
        assert_eq!(write(2e6, Form::Size), "2.0 MB");
    }

    #[test]
    fn a_number_runs_only_among_its_like() {
        let words = |count: usize| Words::count(count).after(" parts");
        assert!(words(3).is_like(&words(9)) && words(3).text(8.0) == "8 parts");
        assert!(!words(3).is_like(&Words::count(3)) && words(3).runs_to(&Words::count(3)));
        assert!(!words(3).runs_to(&"nothing".into()));
        let of = |all: usize| Words::number(3.0, Form::Of(all, " / "));
        assert!(of(8).is_like(&of(9)) && !of(8).is_like(&Words::count(3)));
    }
}
