//! The page of a job: what is being done right now, why it did not work, and the new system before it takes over.

mod arrival;
mod brings;
mod countdown;
mod counting;
mod failure;
mod flow;
pub mod landing;
mod lane;
mod lanes;
mod latest;
mod load;
mod names;
mod network;
mod numbers;
mod pen;
mod phrase;
mod ranking;
mod review;
mod row;
mod seats;
mod sources;
mod stage;
mod verses;

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use gtk::prelude::*;

use super::{
    App, Look,
    bar::{Action, Bar},
    jobs::Job,
    look,
    page::{Living, Page, What},
    widgets::{clear, column, empty, icon, line, paragraph},
    words,
};
use crate::engine::{
    live::{ItemKind, ItemState, Live, State, Step, StepState},
    nixlog::duration,
    prepare::COMPARE,
};
use stage::Stage;

/// The page. It shows one thing at a time, and all of them on the same stage, so that a job and what comes after it are
/// one picture.
pub struct Activity {
    app: Weak<App>,
    whole: gtk::Box,
    stage: RefCell<Option<Stage>>,
    shows: Cell<Shows>,
    bar: RefCell<Bar>,
    /// What everything in it was drawn for.
    look: RefCell<Rc<Look>>,
}

/// What is on the page. The numbers are the times when it happened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Shows {
    /// Not even that there is nothing.
    #[default]
    Blank,
    Nothing,
    Running,
    Failure(i64),
    Landing(i64),
    /// A new system that waits, and whether the configuration is still the same.
    Review(i64, bool),
}

impl Activity {
    pub fn new(app: &Rc<App>) -> Self {
        let whole = column(16.0);
        whole.add_css_class("page");
        Self {
            app: Rc::downgrade(app),
            whole,
            stage: RefCell::default(),
            shows: Cell::default(),
            bar: RefCell::default(),
            look: RefCell::new(look()),
        }
    }

    /// Puts a stage for this job on the page, if it does not have it already.
    fn set_stage(&self, live: &Live) {
        if !self.stage.borrow().as_ref().is_some_and(|stage| stage.is_for(live)) {
            let stage = Stage::new(live);
            clear(&self.whole);
            self.whole.append(&stage.frame);
            self.stage.replace(Some(stage));
        }
    }

    fn run(&self, app: &Rc<App>, job: &Job) {
        self.shows.set(Shows::Running);
        self.set_stage(&job.live);
        let Some(stage) = &*self.stage.borrow() else { return };
        let state = job.live.lock();
        stage.show(&state, app.settings.borrow().jobs.detail);
        self.bar.replace(progress(app, job, &state));
        drop(state);
        if let Some(end) = &*job.end.borrow()
            && !stage.is_closed()
        {
            stage.close(end, &[], None);
        }
    }

    /// Without a job, the page says what came out of the last one.
    fn look_back(&self, app: &Rc<App>) {
        let (finished, landing) = (app.finished.borrow(), app.landing.borrow());
        let (prepared, is_current) = {
            let data = app.data.borrow();
            (data.prepared.clone(), data.is_current)
        };
        let next = match (&*finished, &*landing, &prepared) {
            (Some(finished), ..) => Shows::Failure(finished.time),
            (_, Some(landing), _) => Shows::Landing(landing.time),
            (_, _, Some(prepared)) => Shows::Review(prepared.created, is_current),
            _ => Shows::Nothing,
        };
        let before = self.shows.replace(next);
        // What can be done is not the same all the time, and a new system gets older.
        let is_same = before == next;
        if let Some(finished) = &*finished {
            if !is_same {
                self.set_stage(&finished.live);
                self.on_stage(|stage| failure::show(app, stage, finished));
            }
            self.bar.replace(failure::answers(app, finished));
        } else if let Some(landing) = &*landing {
            if !is_same {
                self.set_stage(&landing.live);
                self.on_stage(|stage| {
                    stage.show(&landing.live.lock(), app.settings.borrow().jobs.detail);
                    landing::show(stage, landing);
                });
            }
            self.bar.replace(landing::answers(app, landing));
        } else if let Some(prepared) = &prepared {
            if !is_same {
                // After a restart of the program, nobody knows the steps any more.
                let live = self.stage.borrow().as_ref().map(|stage| stage.live().clone());
                let live = live.filter(leads_to_a_system).unwrap_or_else(|| Live::new(&[]));
                self.set_stage(&live);
                self.on_stage(|stage| {
                    stage.show(&live.lock(), app.settings.borrow().jobs.detail);
                    review::show(stage, prepared, is_current);
                });
            }
            self.bar.replace(review::answers(app, prepared, is_current));
        } else if !is_same {
            self.stage.take();
            clear(&self.whole);
            let text = "Large jobs show here what they are doing";
            self.whole.append(&empty("flake", "Nothing is going on", text));
            self.bar.take();
        }
    }

    fn on_stage(&self, run: impl Fn(&Stage)) {
        if let Some(stage) = &*self.stage.borrow() {
            run(stage);
        }
    }
}

/// Whether this job built the system that waits.
fn leads_to_a_system(live: &Live) -> bool {
    let state = live.lock();
    state.steps.last().is_some_and(|step| step.name == COMPARE && step.state == StepState::Done)
}

impl Living for Activity {
    fn widget(&self) -> gtk::Widget {
        self.whole.clone().upcast()
    }

    fn update(&self, _: What) {
        let Some(app) = self.app.upgrade() else { return };
        let look = look();
        if !Rc::ptr_eq(&self.look.replace(Rc::clone(&look)), &look) {
            // Everything on it was made for another size or other colors.
            let live = self.stage.borrow().as_ref().map(|stage| stage.live().clone());
            self.stage.replace(live.as_ref().map(Stage::new));
            clear(&self.whole);
            self.on_stage(|stage| self.whole.append(&stage.frame));
            self.shows.set(Shows::Blank);
        }
        match &*app.job.borrow() {
            Some(job) => self.run(&app, job),
            None => self.look_back(&app),
        }
    }

    fn bar(&self) -> Bar {
        self.bar.borrow().clone()
    }

    fn shown(&self, is_shown: bool) {
        // How a switch ended is only news once.
        if let Some(app) = self.app.upgrade().filter(|_| !is_shown) {
            app.landing.take();
            app.forget_nothing();
        }
    }
}

/// What a running job is called, how long it has been running, and a way to stop it.
fn progress(app: &Rc<App>, job: &Job, state: &State) -> Bar {
    let end = job.end.borrow();
    let time = duration(state.steps.iter().filter_map(Step::time).sum());
    // A new system still has to be switched on, and that is the last line of the page.
    let all = state.steps.len() + usize::from(state.steps.last().is_some_and(|step| step.name == COMPARE));
    let at = state.steps.iter().position(|step| step.state == StepState::Active);
    let step = match at {
        _ if end.is_some() => format!("Done in {time}"),
        Some(at) if all > 1 => format!("Step {} of {all}, {time}", at + 1),
        _ => time,
    };
    let stopping = Rc::clone(app);
    let stop = Action::new("stop", "Stop", move || stopping.stop());
    let can_stop = !job.cancel.is_cancelled() && !state.is_critical && end.is_none();
    Bar::new(&job.title, step).action(stop.ready(can_stop))
}

/// What is being done right now, in one line.
pub fn sentence(state: &State) -> String {
    if let Some(pause) = state.pause() {
        return pause;
    }
    let is_first = state.steps.first().is_some_and(|step| step.state == StepState::Active);
    if is_first && state.items.is_empty() && state.received > 0 {
        return format!("{}  ·  {}", state.now, words::size(state.received));
    }
    let names = |kind: ItemKind| -> Vec<&str> {
        let active = state.items.iter().filter(|item| item.kind == kind && item.state == ItemState::Active);
        active.map(|item| item.name.as_str()).collect()
    };
    for (kind, verb) in [(ItemKind::Build, "Building"), (ItemKind::Download, "Downloading")] {
        match names(kind).as_slice() {
            [] => {}
            [one] => return format!("{verb} {one}"),
            [first, second] => return format!("{verb} {first} and {second}"),
            [first, second, rest @ ..] => return format!("{verb} {first}, {second} and {} more", rest.len()),
        }
    }
    state.now.clone()
}

impl App {
    /// Leaves the page after somebody has seen what is on it.
    pub(super) fn dismiss(self: &Rc<Self>, page: Page) {
        self.put_away();
        self.hush();
        self.go(page);
    }
}

/// Something that people should know, in a box of its own.
pub fn notice(symbol: &str, title: &str, text: &str, is_bad: bool) -> gtk::Box {
    let row = line(12.0);
    row.add_css_class("notice");
    if !is_bad {
        row.add_css_class("mild");
    }
    row.append(&icon(symbol));
    let words = column(2.0);
    words.set_hexpand(true);
    words.append(&paragraph(title, &[]));
    if !text.is_empty() {
        words.append(&paragraph(text, &["caption"]));
    }
    row.append(&words);
    row
}
