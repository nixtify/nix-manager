//! Lets the numbers of the page stand still, so that somebody can read them.

use gtk::{Align, prelude::*};

use super::Performance;
use crate::{engine::check::now, ui::widgets::button};

/// The button at the top of the page. Its two sides are equally wide, so nothing moves when it turns.
pub struct Hold {
    pub widget: gtk::Stack,
}

const HOLD: &str = "hold";
const GO_ON: &str = "go on";

impl Hold {
    pub fn new(turn: impl Fn() + Clone + 'static) -> Self {
        let widget = gtk::Stack::builder().valign(Align::Center).build();
        let (hold, go_on) =
            (button("pause", "Pause view", &[], turn.clone()), button("play", "Go on", &["primary"], turn));
        hold.set_tooltip_text(Some("The numbers on this page stand still. Your programs go on"));
        go_on.set_tooltip_text(Some("Show what happens right now"));
        for (side, name) in [(&hold, HOLD), (&go_on, GO_ON)] {
            widget.add_named(side, Some(name));
        }
        Self { widget }
    }

    pub fn show(&self, is_held: bool) {
        self.widget.set_visible_child_name(if is_held { GO_ON } else { HOLD });
    }
}

impl Performance {
    pub(super) fn turn_hold(&self) {
        let is_held = self.feed().is_held();
        self.feed().hold(!is_held);
        self.choose(|choice| choice.held = now());
    }
}
