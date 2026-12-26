//! The step that downloads and builds: how far everything is, how many packages are here, and which ones are worked on.

use std::{cell::RefCell, time::Instant};

use gtk::prelude::*;

use super::{
    super::{look, pane::Pane, widgets::label, words},
    countdown::{self, ALMOST, Countdown},
    flow::Calm,
    lanes::Lanes,
    numbers::{Figure, Figures, Gauge, Head, percent},
    phrase::{Form, Phrase, Words},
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
/// How long the words fade into the first packages, in milliseconds.
const FADES: u32 = 160;

pub struct Load {
    head: Head,
    gauge: Gauge,
    figures: Figures,
    pane: Pane,
    lanes: Lanes,
    /// Has the packages, and words in their place until the first one begins.
    either: gtk::Stack,
    busy: Phrase,
    calm: Calm,
    countdown: RefCell<Countdown>,
}

impl Load {
    /// Puts everything into the place for this step.
    pub fn new(whole: &gtk::Box) -> Self {
        let (head, gauge, figures, lanes) = (Head::new("100 %"), Gauge::new(), Figures::new(), Lanes::new());
        let pane = Pane::new("In progress");
        let busy = Phrase::hugging(&["mono", "quiet"]);
        pane.set_aside(&busy);
        let either = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(if look().animations { FADES } else { 0 })
            .build();
        let waiting = label("Nothing has begun yet", &["dim"]);
        waiting.set_halign(gtk::Align::Center);
        either.add_named(&waiting, Some(WAITING));
        either.add_named(&lanes, Some(PACKAGES));
        pane.add_row(&either);
        let front = gtk::Box::new(gtk::Orientation::Vertical, whole.spacing());
        for part in
            [head.row.upcast_ref::<gtk::Widget>(), gauge.area().upcast_ref(), figures.row.upcast_ref()]
        {
            front.append(part);
        }
        whole.append(&front);
        whole.append(&pane);
        Self {
            head,
            gauge,
            figures,
            pane,
            lanes,
            either,
            busy,
            calm: Calm::default(),
            countdown: RefCell::default(),
        }
    }

    /// `most` is how many packages in progress somebody wants to see at once.
    pub fn show(&self, state: &State, detail: Detail, most: Option<usize>) {
        let part = state.step_fraction().unwrap_or(0.0);
        self.gauge.show(part);
        self.pane.set_vexpand(most.is_none());
        self.lanes.set_most(most);
        self.lanes.show(state, detail == Detail::Detailed);
        let ((fetched, fetches), (built, builds)) =
            (state.count(ItemKind::Download), state.count(ItemKind::Build));
        // On the other level, the pane of the network says how fast it is.
        let speed = state.speed().filter(|_| detail == Detail::Tidy);
        let first: Words = match state.to_receive {
            _ if fetches == 0 && builds == 0 => state.now.clone().into(),
            _ if fetches == 0 => "Nothing to download".into(),
            all if fetched == fetches => {
                format!("{} downloaded", words::size(all.max(state.received))).into()
            }
            all => {
                let form = if all > 0 { Form::SizeOf(all, " of ") } else { Form::Size };
                let speed = speed.map(|speed| format!(", {}", words::rate(speed)));
                Words::number(state.received as f64, form).after(speed.unwrap_or_default())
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
            let number = Words::number(built as f64, Form::Of(builds, " / "));
            self.head.show(number, "built".into(), left.into(), state.pause());
            self.figures.show(&[Figure { number: "None".into(), widest: 4, name: "to download" }]);
        } else {
            self.head.show(percent(part), first, left.into(), state.pause());
            self.figures.show(&figures(state, (fetched, fetches), (built, builds)));
        }
        let busy = state.items.iter().filter(|item| item.state == ItemState::Active).count();
        self.lanes.expect(busy);
        let has_begun = busy + fetched + built > 0;
        self.either.set_visible_child_name(if has_begun { PACKAGES } else { WAITING });
        // Both count the same packages, so they change together.
        if self.calm.is_due(Instant::now()) {
            self.busy.hurry();
            self.busy.say(if busy > 0 { format!("{busy} at once") } else { String::new() });
            self.lanes.count(state);
        }
    }

    /// Nobody will ask it again.
    pub fn settle(&self) {
        self.head.settle();
        self.gauge.settle();
        self.figures.settle();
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
        parts.map(|((done, all), name)| Figure::part(done as f64, Form::Of(all, " / "), name)).collect();
    if state.to_unpack > 0 {
        let form = Form::SizeOf(state.to_unpack, " / ");
        figures.push(Figure::part(state.unpacked() as f64, form, "unpacked"));
    }
    figures
}
