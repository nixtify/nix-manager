//! Where somebody is in the history. Rows open, close, come and go, and what somebody looks at stays where it is.

use gtk::{Orientation, graphene, prelude::*};

use super::{
    super::{
        look,
        motion::{self, Spring},
    },
    moment::Moment,
};

/// How fast the pane goes after a row that opens.
const PULL: f64 = 900.0;

pub struct Place {
    history: gtk::Box,
}

/// A row, and how far below the upper edge of the pane it begins.
pub struct Held {
    number: u32,
    below: f64,
}

impl Place {
    pub fn new(history: &gtk::Box) -> Self {
        Self { history: history.clone() }
    }

    fn scroll(&self) -> Option<gtk::Adjustment> {
        let scroller = self.history.ancestor(gtk::ScrolledWindow::static_type());
        scroller.and_downcast::<gtk::ScrolledWindow>().map(|scroller| scroller.vadjustment())
    }

    /// Where a row begins and ends in the history, as it was drawn last.
    fn bounds(&self, row: &Moment) -> Option<(f64, f64)> {
        let bounds: graphene::Rect = row.whole.compute_bounds(&self.history)?;
        Some((bounds.y().into(), (bounds.y() + bounds.height()).into()))
    }

    /// Remembers where the row is that somebody has just opened or closed. It has to be in view as a whole.
    pub fn hold(&self, number: u32, row: &Moment) -> Option<Held> {
        let (top, _) = self.bounds(row)?;
        Some(Held { number, below: (top - self.scroll()?.value()).max(0.0) })
    }

    /// Remembers where the first row is that is in view. Whoever is at the very top sees what is new there.
    pub fn hold_first<'a>(&self, rows: impl Iterator<Item = (&'a u32, &'a Moment)>) -> Option<Held> {
        let value = self.scroll()?.value();
        let seen = rows.filter_map(|(number, row)| Some((*number, self.bounds(row)?)));
        let first =
            seen.filter(|(_, (_, end))| *end > value).min_by(|one, other| one.1.0.total_cmp(&other.1.0));
        first.filter(|_| value > 0.0).map(|(number, (top, _))| Held { number, below: top - value })
    }

    /// Puts a row back to where it was, whatever is above it now.
    pub fn restore<'a>(&self, held: &Held, rows: impl Iterator<Item = (u32, &'a Moment)>) {
        let Some(scroll) = self.scroll() else { return };
        let width = self.history.width();
        let above = rows.take_while(|(number, _)| *number != held.number);
        let top: i32 = above.map(|(_, row)| row.whole.measure(Orientation::Vertical, width).1).sum();
        let value = f64::from(top) - held.below;
        // More rows make it longer, but only when they are drawn.
        scroll.set_upper(scroll.upper().max(value + scroll.page_size()));
        scroll.set_value(value);
    }

    /// Brings a row that opens at the lower end into view while it grows, until half of the pane belongs to it.
    pub fn follow(&self, row: &Moment) {
        let Some(scroll) = self.scroll() else { return };
        let (history, revealer, spring) = (self.history.clone(), row.revealer.clone(), Spring::default());
        spring.jump(scroll.value());
        motion::run(&row.whole, move |row, seconds| {
            let Some(bounds) = row.compute_bounds(&history) else { return false };
            let page = scroll.page_size();
            let end = f64::from(bounds.y()) + f64::from(bounds.height()).min(page / 2.0);
            let goal = end - page;
            if goal <= spring.at() {
                return !revealer.is_child_revealed();
            }
            if !look().animations {
                spring.jump(goal);
            }
            let moves = spring.step(goal, seconds, PULL, 0.0);
            scroll.set_value(spring.at());
            moves || !revealer.is_child_revealed()
        });
    }
}
