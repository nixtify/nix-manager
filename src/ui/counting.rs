//! A step that goes through many things: how many there were, how much of it is done, and the last ones by name.

use gtk::prelude::*;

use super::{
    drawings::Blocks,
    numbers::{Head, THICK, percent},
    ticker::Ticker,
    words,
};
use crate::engine::{
    live::{ItemKind, State, Step},
    nixlog::figure,
    prepare, storage,
};

pub struct Counting {
    head: Head,
    blocks: Blocks,
    ticker: Ticker,
}

impl Counting {
    pub fn new(whole: &gtk::Box) -> Self {
        let (head, blocks, ticker) = (Head::new("00,000"), Blocks::new(THICK), Ticker::new(5));
        for part in [head.row.upcast_ref::<gtk::Widget>(), blocks.area.upcast_ref(), ticker.upcast_ref()] {
            whole.append(part);
        }
        Self { head, blocks, ticker }
    }

    pub fn show(&self, state: &State, step: &Step, reads: bool) {
        self.blocks.area.set_visible(state.fraction.is_some());
        self.blocks.show(state.fraction.unwrap_or(0.0));
        self.ticker.set_visible(step.told > 0);
        self.ticker.show(step);
        if !reads {
            return;
        }
        let say = |number: &str, first: &str, second: &str| self.head.show(number, first, second, state.pause());
        let gone = state.count(ItemKind::Delete).0;
        let (done, all) = state.counted;
        let files = state.reading.all();
        match &*step.name {
            prepare::WORK_OUT if files > 0 => {
                say(&figure(files), "files read", &state.now);
            }
            storage::DELETE => {
                let of = if state.to_receive > 0 {
                    format!("of about {}, {} parts", words::size(state.to_receive), figure(gone))
                } else {
                    format!("{} parts", figure(gone))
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
}
