//! The step that downloads and builds: how far everything is, how many packages are here, and which ones are worked on.

use std::{cell::RefCell, time::Instant};

use gtk::prelude::*;

use super::{
    super::{
        drawings::Blocks,
        pane::Pane,
        widgets::{label, set_text},
        words,
    },
    countdown::{self, ALMOST, Countdown},
    lanes::Lanes,
    numbers::{Figure, Figures, Head, THICK, percent},
};
use crate::{
    config::Detail,
    engine::{
        live::{ItemKind, ItemState, State},
        nixlog::figure,
        past,
    },
};

const WAITING: &str = "waiting";
const PACKAGES: &str = "packages";

pub struct Load {
    head: Head,
    blocks: Blocks,
    figures: Figures,
    pane: Pane,
    lanes: Lanes,
    /// Has the packages, and words in their place until the first one begins.
    either: gtk::Stack,
    busy: gtk::Label,
    countdown: RefCell<Countdown>,
}

impl Load {
    /// Puts everything into the place for this step.
    pub fn new(whole: &gtk::Box) -> Self {
        let (head, blocks, figures, lanes) =
            (Head::new("100 %"), Blocks::new(THICK), Figures::new(), Lanes::new());
        let pane = Pane::new("In progress");
        let busy = label("", &["mono", "quiet"]);
        pane.set_aside(&busy);
        let either = gtk::Stack::new();
        let waiting = label("Nothing has begun yet", &["dim"]);
        waiting.set_halign(gtk::Align::Center);
        either.add_named(&waiting, Some(WAITING));
        either.add_named(&lanes, Some(PACKAGES));
        pane.add_row(&either);
        let front = gtk::Box::new(gtk::Orientation::Vertical, whole.spacing());
        for part in [head.row.upcast_ref::<gtk::Widget>(), blocks.area.upcast_ref(), figures.row.upcast_ref()]
        {
            front.append(part);
        }
        whole.append(&front);
        whole.append(&pane);
        Self { head, blocks, figures, pane, lanes, either, busy, countdown: RefCell::default() }
    }

    /// `most` is how many packages in progress somebody wants to see at once.
    pub fn show(&self, state: &State, detail: Detail, most: Option<usize>, reads: bool) {
        let part = state.step_fraction().unwrap_or(0.0);
        self.blocks.show(part);
        self.pane.set_vexpand(most.is_none());
        self.lanes.set_most(most);
        self.lanes.show(state, detail == Detail::Detailed, reads);
        if !reads {
            return;
        }
        let ((fetched, fetches), (built, builds)) =
            (state.count(ItemKind::Download), state.count(ItemKind::Build));
        // On the other level, the pane of the network says how fast it is.
        let speed = state.speed().filter(|_| detail == Detail::Tidy);
        let first = match state.to_receive {
            _ if fetches == 0 && builds == 0 => state.now.clone(),
            _ if fetches == 0 => "Nothing to download".into(),
            all if fetched == fetches => format!("{} downloaded", words::size(all.max(state.received))),
            all => {
                let amount =
                    if all > 0 { words::share(state.received, all) } else { words::size(state.received) };
                speed.map_or(amount.clone(), |speed| format!("{amount}, {}", words::rate(speed)))
            }
        };
        let mut left = self.left(state);
        if left.is_empty() && fetched == fetches && built < builds {
            left = "Time left is not known".into();
        }
        // Nobody knows how far the first builds are, and a percent that stands still would look broken.
        let is_open = fetches == 0 && builds > 0 && part == 0.0;
        if fetches == 0 && builds > 0 {
            self.head.expect(&format!("{0} / {0}", figure(builds)));
        }
        if is_open {
            self.head.show(&format!("{built} / {}", figure(builds)), "built", &left, state.pause());
            self.figures.show(&[Figure { number: "None".into(), widest: 4, name: "to download" }]);
        } else {
            self.head.show(&percent(part), &first, &left, state.pause());
            self.figures.show(&figures(state, (fetched, fetches), (built, builds)));
        }
        let busy = state.items.iter().filter(|item| item.state == ItemState::Active).count();
        self.lanes.expect(busy);
        let has_begun = busy + fetched + built > 0;
        self.either.set_visible_child_name(if has_begun { PACKAGES } else { WAITING });
        set_text(&self.busy, &format!("{busy} at once"));
        self.busy.set_visible(busy > 0);
    }

    /// How long it will still take, as far as anybody can know. Something that was never built here can take a second or
    /// an hour.
    fn left(&self, state: &State) -> String {
        let (left, what, almost) = match state.past.left(state) {
            Some(left) => (Some(left), "left", ALMOST),
            None => (past::loading(state), "to download", "Nearly all is downloaded"),
        };
        let shown = self.countdown.borrow_mut().tell(left, Instant::now());
        shown.map(|left| countdown::words(left, what, almost)).unwrap_or_default()
    }
}

/// Only what there is something of.
fn figures(state: &State, fetched: (usize, usize), built: (usize, usize)) -> Vec<Figure> {
    let parts = [(fetched, "downloaded"), (built, "built")].into_iter().filter(|((_, all), _)| *all > 0);
    let mut figures: Vec<Figure> =
        parts.map(|((done, all), name)| Figure::part(&figure(done), &figure(all), name)).collect();
    if state.to_unpack > 0 {
        let share = words::share(state.unpacked(), state.to_unpack);
        let (done, all) = share.split_once(" of ").unwrap_or(("0", &share));
        figures.push(Figure::part(done, all, "unpacked"));
    }
    figures
}
