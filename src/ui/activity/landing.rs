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
use crate::{engine::live::Live, view::jobs::Takeover};

/// How a switch ended. It is there until somebody has seen it.
pub struct Landing {
    pub live: Live,
    pub time: i64,
    pub takeover: Takeover,
    /// Services that did not start.
    pub failed: Vec<String>,
}

pub fn show(stage: &Stage, landing: &Landing) {
    let (title, text) = match landing.takeover {
        Takeover::NextStart => ("Ready for the next start", "Until then, everything stays as it is."),
        _ => ("Your new system is running", "The one before is still there, under Generations."),
    };
    let mut parts: Vec<gtk::Widget> = Vec::new();
    if !landing.failed.is_empty() {
        let title = format!("{} did not start", words::count(landing.failed.len(), "service"));
        parts.push(notice("alert", &title, &landing.failed.join(", "), true).upcast());
    }
    if landing.takeover == Takeover::AlmostComplete {
        let text = "The kernel or another basic part is new. Until then, the old one goes on running.";
        parts.push(notice("power", "A restart brings the last part", text, false).upcast());
    }
    parts.push(paragraph(text, &["dim"]).upcast());
    stage.close(title, &parts, None);
}

pub fn answers(app: &Rc<App>, landing: &Landing) -> Bar {
    let closing = Rc::clone(app);
    let done = Action::new("check", "Done", move || closing.dismiss(Page::Overview));
    Bar::new(landing.takeover.word(), words::moment(landing.time)).action(done.best())
}
