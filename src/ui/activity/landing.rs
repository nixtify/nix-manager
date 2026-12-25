//! The switch is over: what runs now, and what still needs a restart.

use std::rc::Rc;

use gtk::prelude::*;

use super::{
    super::{
        App,
        bar::{Action, Bar},
        page::Page,
        widgets::paragraph,
        words,
    },
    notice,
    stage::Stage,
};
use crate::engine::{live::Live, root::Done};

/// How a switch ended. It is there until somebody has seen it.
pub struct Landing {
    pub live: Live,
    pub time: i64,
    pub ending: Ending,
    /// Services that did not start.
    pub failed: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Complete,
    /// It runs, but the kernel or something else that only a restart can replace is still the old one.
    AlmostComplete,
    NextStart,
}

impl Ending {
    pub fn word(self) -> &'static str {
        if self == Self::NextStart { "Prepared" } else { "Switched" }
    }

    /// `now` is what somebody wanted.
    pub fn of(done: &Done, now: bool, needs_restart: bool) -> Self {
        match () {
            () if !now || done.needs_restart => Self::NextStart,
            () if needs_restart => Self::AlmostComplete,
            () => Self::Complete,
        }
    }
}

pub fn show(stage: &Stage, landing: &Landing) {
    let (title, text) = match landing.ending {
        Ending::NextStart => ("Ready for the next start", "Until then, everything stays as it is."),
        _ => ("Your new system is running", "The one before is still there, under Generations."),
    };
    let mut parts: Vec<gtk::Widget> = Vec::new();
    if !landing.failed.is_empty() {
        let title = format!("{} did not start", words::count(landing.failed.len(), "service"));
        parts.push(notice("alert", &title, &landing.failed.join(", "), true).upcast());
    }
    if landing.ending == Ending::AlmostComplete {
        let text = "The kernel or another basic part is new. Until then, the old one goes on running.";
        parts.push(notice("power", "A restart brings the last part", text, false).upcast());
    }
    parts.push(paragraph(text, &["dim"]).upcast());
    stage.close(title, &parts, None);
}

pub fn answers(app: &Rc<App>, landing: &Landing) -> Bar {
    let closing = Rc::clone(app);
    let done = Action::new("check", "Done", move || closing.dismiss(Page::Overview));
    Bar::new(landing.ending.word(), words::moment(landing.time)).action(done.best())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_can_end_in_three_ways() {
        let done = |needs_restart: bool| Done { needs_restart, failed: Vec::new() };
        assert_eq!(Ending::of(&done(false), true, false), Ending::Complete);
        assert_eq!(Ending::of(&done(false), true, true), Ending::AlmostComplete);
        assert_eq!(Ending::of(&done(true), true, true), Ending::NextStart);
        assert_eq!(Ending::of(&done(false), false, true), Ending::NextStart);
    }
}
