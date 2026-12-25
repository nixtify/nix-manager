//! The step that downloads and builds: how far everything is, how many packages are here, and which ones are worked on.

use std::{cell::RefCell, time::Instant};

use gtk::prelude::*;

use super::{
    countdown::{self, Countdown},
    drawings::Blocks,
    lanes::Lanes,
    numbers::{Figures, Head, THICK, percent},
    pane::Pane,
    widgets::{label, set_text},
    words,
};
use crate::{
    config::Detail,
    engine::{
        live::{ItemKind, ItemState, State},
        nixlog::figure,
        past,
    },
};

pub struct Load {
    head: Head,
    blocks: Blocks,
    figures: Figures,
    lanes: Lanes,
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
        pane.add_row(&lanes);
        pane.set_vexpand(true);
        for part in [head.row.upcast_ref::<gtk::Widget>(), blocks.area.upcast_ref(), figures.row.upcast_ref()]
        {
            whole.append(part);
        }
        whole.append(&pane);
        Self { head, blocks, figures, lanes, busy, countdown: RefCell::default() }
    }

    pub fn show(&self, state: &State, detail: Detail, reads: bool) {
        let part = state.step_fraction().unwrap_or(0.0);
        self.blocks.show(part);
        self.lanes.show(state, detail == Detail::Detailed, reads);
        if !reads {
            return;
        }
        let ((fetched, fetches), (built, builds)) =
            (state.count(ItemKind::Download), state.count(ItemKind::Build));
        let first = match (fetches, state.to_receive) {
            (0, _) if builds == 0 => state.now.clone(),
            (0, _) => "Nothing to download".into(),
            (_, 0) => words::size(state.received),
            (_, all) => words::share(if fetched == fetches { all } else { state.received }, all),
        };
        self.head.show(&percent(part), &first, &self.left(state), state.pause());

        let of = |(done, all): (usize, usize), done_name, name| match all {
            0 => ("Nothing".into(), name),
            _ => (format!("{} / {}", figure(done), figure(all)), done_name),
        };
        let mut figures = vec![
            of((fetched, fetches), "downloaded", "to download"),
            of((built, builds), "built", "to build"),
        ];
        // There is no room for a third one everywhere. Where there is, it keeps its place on both levels.
        if !super::narrow() {
            let is_wanted = detail == Detail::Detailed && state.to_unpack > 0;
            let amount = || words::share(state.unpacked(), state.to_unpack).replace(" of ", " / ");
            figures.push(if is_wanted { (amount(), "unpacked") } else { Default::default() });
        }
        self.figures.show(&figures);
        let busy = state.items.iter().filter(|item| item.state == ItemState::Active).count();
        set_text(&self.busy, &if busy > 0 { format!("{busy} at once") } else { String::new() });
    }

    /// How long it will still take, as far as anybody can know. Something that was never built here can take a second or
    /// an hour.
    fn left(&self, state: &State) -> String {
        let (left, what) = match state.past.left(state) {
            Some(left) => (Some(left), "left"),
            None => (past::loading(state), "to download"),
        };
        let shown = self.countdown.borrow_mut().tell(left, Instant::now());
        shown.map(|left| countdown::words(left, what)).unwrap_or_default()
    }
}
