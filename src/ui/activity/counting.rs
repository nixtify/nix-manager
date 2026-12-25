//! A step that goes through many things: how many there were, how much of it is done, and what it is about right now.

use std::{
    cell::{Cell, RefCell},
    cmp::Reverse,
    time::Instant,
};

use gtk::prelude::*;

use super::{
    super::{drawings::Blocks, pane::Pane, words},
    countdown::{self, ALMOST, Countdown},
    names::{Entry, Names},
    numbers::{Head, THICK, percent},
};
use crate::engine::{
    live::{Item, ItemKind, State, Step},
    nixlog::figure,
    prepare,
    reading::Group,
    storage,
};

/// So many of the things that a step goes through can be seen at once, if nothing else says how many there are.
const ROWS: usize = 8;

pub struct Counting {
    head: Head,
    blocks: Blocks,
    pane: Pane,
    names: Names,
    countdown: RefCell<Countdown>,
    /// How many lines of the step were shown or left out.
    told: Cell<usize>,
}

impl Counting {
    pub fn new(name: &str, whole: &gtk::Box) -> Self {
        let (head, blocks) = (Head::new("00,000"), Blocks::new(THICK));
        let title = match name {
            prepare::WORK_OUT => "Reading",
            prepare::COMPARE => "Systems",
            prepare::SWITCH => "Services",
            storage::DELETE => "Largest of them",
            storage::LINK => "Looking at",
            _ => "So far",
        };
        let names = if name == prepare::WORK_OUT { Names::table() } else { Names::list() };
        let pane = Pane::new(title);
        pane.add_row(&names);
        match name {
            prepare::WORK_OUT => names.set_rows(Group::ALL.len()),
            storage::DELETE => pane.set_vexpand(true),
            _ => names.set_rows(ROWS),
        }
        pane.set_visible(false);
        for part in [head.row.upcast_ref::<gtk::Widget>(), blocks.area.upcast_ref(), pane.upcast_ref()] {
            whole.append(part);
        }
        Self { head, blocks, pane, names, countdown: RefCell::default(), told: Cell::default() }
    }

    pub fn show(&self, state: &State, step: &Step, reads: bool) {
        self.blocks.show(state.fraction.unwrap_or(0.0));
        if !reads {
            return;
        }
        self.blocks.area.set_visible(state.fraction.is_some());
        self.count(state, step);
        match &*step.name {
            prepare::WORK_OUT => self.names.show(files(state)),
            storage::DELETE => self.names.show(largest(state, self.names.room())),
            _ => self.follow(step),
        }
        self.pane.set_visible(self.names.has_any());
    }

    fn count(&self, state: &State, step: &Step) {
        let say = |number: &str, first: &str, second: &str| {
            self.head.show(number, first, second, state.pause());
        };
        let (done, all) = state.counted;
        let files = state.reading.all();
        match &*step.name {
            prepare::WORK_OUT if files > 0 => say(&figure(files), "files read", &self.left(state, step)),
            storage::DELETE => {
                let parts = words::count(state.count(ItemKind::Delete).0, "part");
                let of = match state.to_receive {
                    0 => parts,
                    all => format!("of about {}, {parts}", words::size(all)),
                };
                say(&words::size(state.received), "freed", &of);
            }
            storage::LINK if all > 0 => {
                let first = format!("{} of {} packages", figure(done), figure(all));
                let freed = format!("{} freed so far", words::size(state.received));
                say(&percent(state.fraction.unwrap_or(0.0)), &first, &freed);
            }
            prepare::PASSWORD => say("", &state.now, "Your desktop asks for it"),
            _ => say("", &state.now, ""),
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
        let most = if new > self.names.room() { 1 } else { new };
        for line in &step.lines[step.lines.len().saturating_sub(most)..] {
            self.names.add(Entry::new(&line.name, "", &line.detail));
        }
    }
}

/// How many files of each kind were read, and the last one of them.
fn files(state: &State) -> Vec<Entry> {
    let entry = |group: Group| {
        let (count, last) = state.reading.of(group);
        (count > 0).then(|| Entry::new(group.name(), last, figure(count)))
    };
    Group::ALL.into_iter().filter_map(entry).collect()
}

/// What gives back the most.
fn largest(state: &State, count: usize) -> Vec<Entry> {
    let mut gone: Vec<&Item> = state.items.iter().filter(|item| item.kind == ItemKind::Delete).collect();
    let by_size = |item: &&Item| Reverse(item.size);
    if gone.len() > count {
        gone.select_nth_unstable_by_key(count, by_size);
        gone.truncate(count);
    }
    gone.sort_by_key(by_size);
    let entry = |item: &Item| Entry::new(&item.name, words::version(&item.version), words::size(item.size));
    gone.into_iter().map(entry).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_come_first() {
        let item = |name: &str, size: u64| Item {
            name: name.into(),
            size,
            kind: ItemKind::Delete,
            ..Item::default()
        };
        let live = crate::engine::live::Live::new(&[]);
        live.lock().items = vec![item("a", 5), item("b", 700), item("c", 90), item("d", 1)];
        let names = |count| -> Vec<String> {
            largest(&live.lock(), count).into_iter().map(|entry| entry.name).collect()
        };
        assert_eq!(
            (names(2), names(9)),
            (vec!["b".into(), "c".into()], ["b", "c", "a", "d"].map(String::from).to_vec())
        );
    }
}
