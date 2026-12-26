//! A step that goes through many things: how many there were, how much of it is done, and what it is about right now.

use std::{
    cell::{Cell, RefCell},
    time::Instant,
};

use gtk::prelude::*;

use super::{
    super::{pane::Pane, words},
    countdown::{self, ALMOST, Countdown},
    names::{Entry, Names},
    numbers::{Gauge, Head, percent},
    phrase::{Form, Words},
    ranking::Ranking,
};
use crate::engine::{
    live::{Item, ItemKind, State, Step},
    prepare,
    reading::Group,
    storage,
};

/// So many of the things that a step goes through can be seen at once, if nothing else says how many there are.
const ROWS: usize = 8;

pub struct Counting {
    head: Head,
    gauge: Gauge,
    pane: Pane,
    names: Names,
    countdown: RefCell<Countdown>,
    /// How many lines of the step were shown or left out.
    told: Cell<usize>,
    ranking: RefCell<Ranking>,
}

impl Counting {
    pub fn new(name: &str, whole: &gtk::Box) -> Self {
        let (head, gauge) = (Head::new(widest(name)), Gauge::new());
        let title = match name {
            prepare::WORK_OUT => "Reading",
            prepare::COMPARE => "Systems",
            prepare::SWITCH => "Services",
            storage::DELETE => "Largest of them",
            storage::LINK => "Looking at",
            _ => "So far",
        };
        let names = match name {
            prepare::WORK_OUT => Names::table(Group::ALL.map(Group::name)),
            storage::LINK => Names::stream(),
            _ => Names::list(),
        };
        let pane = Pane::new(title);
        pane.add_row(&names);
        match name {
            prepare::WORK_OUT => names.set_rows(Group::ALL.len()),
            storage::DELETE => pane.set_vexpand(true),
            _ => names.set_rows(ROWS),
        }
        // These always have something to list, so its room is there from the start.
        let lists = [prepare::WORK_OUT, storage::LOOK_AROUND, storage::DELETE, storage::LINK].contains(&name);
        pane.set_visible(lists);
        gauge.area().set_visible(false);
        for part in [head.row.upcast_ref::<gtk::Widget>(), gauge.area().upcast_ref(), pane.upcast_ref()] {
            whole.append(part);
        }
        Self {
            head,
            gauge,
            pane,
            names,
            countdown: RefCell::default(),
            told: Cell::default(),
            ranking: RefCell::default(),
        }
    }

    pub fn show(&self, state: &State, step: &Step) {
        self.gauge.show(state.fraction.unwrap_or(0.0));
        self.gauge.area().set_visible(state.fraction.is_some());
        self.count(state, step);
        match &*step.name {
            prepare::WORK_OUT => self.names.show(files(state)),
            storage::DELETE => self.names.show(self.largest(state)),
            _ => self.follow(step),
        }
        if self.names.has_any() {
            self.pane.set_visible(true);
        }
    }

    /// Nobody will ask it again.
    pub fn settle(&self) {
        self.head.settle();
        self.gauge.settle();
        self.names.settle();
    }

    /// A number that will come has its place from the start.
    fn count(&self, state: &State, step: &Step) {
        let say = |number: Words, first: Words, second: Words| {
            self.head.show(number, first, second, state.pause());
        };
        let now = || Words::from(state.now.clone());
        let received = Words::number(state.received as f64, Form::Size);
        match &*step.name {
            prepare::WORK_OUT => {
                say(Words::count(state.reading.all()), "files read".into(), self.left(state, step).into())
            }
            storage::DELETE => {
                let count = state.count(ItemKind::Delete).0;
                let of = match state.to_receive {
                    0 => String::new(),
                    all => format!("of about {}, ", words::size(all)),
                };
                let parts = Words::count(count).before(of).after(if count == 1 { " part" } else { " parts" });
                say(received, "freed".into(), parts);
            }
            storage::LINK => match state.counted {
                (_, 0) => say(percent(0.0), now(), Words::default()),
                (done, all) => {
                    let looked = Words::number(done as f64, Form::Of(all, " of ")).after(" packages");
                    say(percent(state.fraction.unwrap_or(0.0)), looked, received.after(" freed so far"));
                }
            },
            prepare::PASSWORD => say(Words::default(), now(), "Your desktop asks for it".into()),
            _ => say(Words::default(), now(), Words::default()),
        }
    }

    /// The last time knows about how long this step takes.
    fn left(&self, state: &State, step: &Step) -> String {
        let left = state.past.step(&step.name).zip(step.time());
        let left = left.and_then(|(usual, spent)| usual.checked_sub(spent));
        let shown = self.countdown.borrow_mut().tell(left, Instant::now());
        shown.map_or_else(|| state.now.clone(), |left| countdown::words(left, "left", ALMOST))
    }

    /// Takes what the step has said since the last time, as far as anybody can read it.
    fn follow(&self, step: &Step) {
        let new = step.told - self.told.replace(step.told);
        let most = new.min(self.names.free()).min(step.lines.len());
        let lines = &step.lines[step.lines.len() - most..];
        self.names.bring(lines.iter().map(|line| Entry::new(&line.name, &line.detail, "")).collect());
    }

    /// What gives back the most.
    fn largest(&self, state: &State) -> Vec<Entry> {
        let entry =
            |item: &Item| Entry::new(&item.name, words::version(&item.version), words::size(item.size));
        let mut ranking = self.ranking.borrow_mut();
        let shown = ranking.follow(&state.items, self.names.room(), Instant::now());
        shown.iter().filter_map(|at| state.items.get(*at)).map(entry).collect()
    }
}

/// The longest number that a step can have.
fn widest(name: &str) -> &'static str {
    match name {
        storage::DELETE => "000.0 MB",
        storage::LINK => "100 %",
        _ => "00,000",
    }
}

/// How many files of each kind were read, and the last one of them.
fn files(state: &State) -> Vec<Entry> {
    let entry = |group: Group| {
        let (count, last) = state.reading.of(group);
        (count > 0).then(|| Entry::counted(group.name(), last, count))
    };
    Group::ALL.into_iter().filter_map(entry).collect()
}
