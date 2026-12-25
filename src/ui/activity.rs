//! The page of a job: what is being done right now, why it did not work, and the new system before it takes over.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use gtk::prelude::*;

use super::{
    App, Look,
    bar::{Action, Bar},
    diff,
    jobs::{Finished, Job},
    look, motion,
    page::{Living, Page, What},
    sheets,
    stage::Stage,
    system,
    widgets::{
        Section, badge, card, clear, column, empty, icon, label, line, paragraph, px, scrolled,
        split, titled,
    },
    words,
};
use crate::engine::{
    explain::Again,
    history::Task,
    live::{ItemKind, ItemState, State, Step, StepState},
    nixlog::duration,
    prepare::{COMPARE, Prepared},
    store::{self, Kind},
};

/// Width of the column that says what a new system brings.
const SIDE: f32 = 330.0;

/// The page. It shows one thing at a time, and builds that once.
pub struct Activity {
    app: Weak<App>,
    whole: gtk::Box,
    shows: RefCell<Shows>,
    bar: RefCell<Bar>,
    /// What everything in it was drawn for.
    look: RefCell<Rc<Look>>,
}

enum Shows {
    Nothing,
    Running(Stage),
    /// A failure, by the time when it happened.
    Failed(i64),
    /// A new system that waits, by the time when it was built, and whether the configuration is still the same.
    Review(i64, bool),
}

impl Activity {
    pub fn new(app: &Rc<App>) -> Self {
        let whole = column(16.0);
        whole.add_css_class("page");
        Self {
            app: Rc::downgrade(app),
            whole,
            shows: RefCell::new(Shows::Nothing),
            bar: RefCell::default(),
            look: RefCell::new(look()),
        }
    }

    fn run(&self, app: &Rc<App>, job: &Job, is_other: bool) {
        let mut shows = self.shows.borrow_mut();
        if is_other || !matches!(&*shows, Shows::Running(stage) if stage.is_for(&job.live)) {
            let stage = Stage::new(&job.live);
            clear(&self.whole);
            self.whole.append(&stage.frame);
            *shows = Shows::Running(stage);
        }
        let Shows::Running(stage) = &*shows else { return };
        let state = job.live.lock();
        stage.show(&state, app.settings.borrow().ui.jobs);
        self.bar.replace(progress(app, job, &state));
        drop(state);
        if let Some(end) = &*job.end.borrow() {
            stage.close(end);
        }
    }

    /// Builds the page if it is about something else now.
    fn write(&self, app: &Rc<App>, is_other: bool) {
        let (finished, prepared) = (app.finished.borrow(), app.data.borrow().prepared.clone());
        let is_current = app.data.borrow().is_current;
        let next = match (&*finished, &prepared) {
            (Some(finished), _) => Shows::Failed(finished.time),
            (None, Some(prepared)) => Shows::Review(prepared.created, is_current),
            (None, None) => Shows::Nothing,
        };
        let is_same = match (&*self.shows.borrow(), &next) {
            (Shows::Failed(before), Shows::Failed(now)) => before == now,
            (Shows::Review(before, was_current), Shows::Review(now, is_current)) => {
                (before, was_current) == (now, is_current)
            }
            (Shows::Nothing, Shows::Nothing) => self.whole.first_child().is_some(),
            _ => false,
        };
        self.shows.replace(next);
        if is_same && !is_other {
            return;
        }
        clear(&self.whole);
        let bar = match (&*finished, &prepared) {
            (Some(finished), _) => failed(app, &self.whole, finished),
            (None, Some(prepared)) => {
                let content = column(16.0);
                let bar = review(app, &content, prepared);
                self.whole.append(&scrolled(&content));
                bar
            }
            (None, None) => {
                let text = "Large jobs show here what they are doing";
                self.whole.append(&empty("flake", "Nothing is going on", text));
                Bar::default()
            }
        };
        self.bar.replace(bar);
    }
}

impl Living for Activity {
    fn widget(&self) -> gtk::Widget {
        self.whole.clone().upcast()
    }

    fn update(&self, _: What) {
        let Some(app) = self.app.upgrade() else { return };
        let look = look();
        let is_other = !Rc::ptr_eq(&self.look.replace(Rc::clone(&look)), &look);
        match &*app.job.borrow() {
            Some(job) => self.run(&app, job, is_other),
            None => self.write(&app, is_other),
        }
    }

    fn bar(&self) -> Bar {
        self.bar.borrow().clone()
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

fn dismiss(app: &Rc<App>, page: Page) {
    app.put_away();
    app.hush();
    app.go(page);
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

/// The song stops at the line where it broke, and that line says why.
fn failed(app: &Rc<App>, content: &gtk::Box, finished: &Finished) -> Bar {
    let Finished { title, task, problem, changed, live, from, .. } = finished;
    let stage = Stage::new(live);
    let (at, name, has_items) = {
        let mut state = live.lock();
        let failed = state.steps.iter().position(|step| step.state == StepState::Failed).unwrap_or(0);
        if let Some(step) = state.steps.get_mut(failed) {
            step.state = StepState::Failed;
        }
        stage.show(&state, app.settings.borrow().ui.jobs);
        (
            failed,
            state.steps.get(failed).map(|step| step.name.clone()).unwrap_or_default(),
            !state.items.is_empty(),
        )
    };
    if !has_items {
        stage.without_picture();
    }
    let body = stage.body(at);
    clear(body);
    let words = column(6.0);
    words.append(&paragraph(&problem.title, &["figure"]));
    if !problem.text().is_empty() {
        words.append(&paragraph(&problem.text(), &["dim"]));
    }
    if let Some(changed) = changed {
        words.append(&paragraph(changed.sentence(), &["dim"]));
    }
    body.append(&words);
    if !problem.excerpt.is_empty() {
        let text = paragraph(&problem.excerpt, &["excerpt"]);
        text.set_selectable(true);
        let scroller = scrolled(&text);
        scroller.set_propagate_natural_height(true);
        scroller.set_min_content_height(px(48.0));
        let inside = card(0.0);
        inside.append(&scroller);
        body.append(&titled("What it said", None, &inside));
    }
    content.append(&stage.frame);

    let where_it_broke = if name.is_empty() { String::new() } else { format!("Stopped at “{name}”") };
    let (closing, page) = (Rc::clone(app), *from);
    let bar = Bar::new(title, where_it_broke)
        .action(Action::new("", "Close", move || dismiss(&closing, page)).quiet());
    let copying = Rc::clone(app);
    let copy = Action::new("copy", "Copy", move || copying.copy_report());
    if *task == Task::Unknown {
        return bar.action(copy.best());
    }
    // A moment after the start, the program does not know yet what there is to try.
    let is_ready = app.data.borrow().is_loaded;
    let once_more = |symbol: &'static str, text: &str, task: Task| {
        let trying = Rc::clone(app);
        Action::new(symbol, text, move || trying.again(task.clone())).ready(is_ready)
    };
    let again = once_more("refresh", "Try again", task.clone());
    let others = problem.source.as_ref().and_then(|source| task.without(source));
    let others = others.map(|others| once_more("download", "Update the others", others));
    // The last one is what helps most.
    match (problem.again, others) {
        (Again::AfterChange, None) => bar.action(again).action(copy.best()),
        (Again::AfterChange, Some(others)) => bar.action(copy).action(again).action(others.best()),
        (Again::Despite(doubt), others) => {
            let anyway = task.despite(doubt).map(|task| once_more("next", "Go on anyway", task));
            let bar = others.into_iter().chain(anyway).fold(bar.action(copy), Bar::action);
            bar.action(again.best())
        }
        (Again::Helps, others) => others.into_iter().fold(bar.action(copy), Bar::action).action(again.best()),
    }
}

/// The new system is built. This says what it brings, before anything happens.
fn review(app: &Rc<App>, content: &gtk::Box, prepared: &Prepared) -> Bar {
    let is_current = app.data.borrow().is_current;
    let head = column(4.0);
    let title = if prepared.is_same { "Nothing changes" } else { "Your new system is ready" };
    head.append(&paragraph(title, &["title"]));
    let about = match store::split_name(&prepared.system).1 {
        _ if prepared.is_same && prepared.updated.is_empty() => {
            "The configuration leads to the system that is running already".into()
        }
        _ if prepared.is_same => "The new sources lead to the system that is running already".into(),
        "" => format!("Built for {}", prepared.host),
        version => format!("NixOS {version}"),
    };
    head.append(&paragraph(&about, &["dim"]));
    content.append(&head);
    if !is_current {
        let text = "Build it again, so that nothing you changed gets lost.";
        content.append(&notice("alert", "The configuration has changed since then", text, true));
    }

    let side = column(16.0);
    if !prepared.is_same {
        brings(&side, prepared);
    }
    for warning in &prepared.warnings {
        side.append(&notice("alert", warning, "", true));
    }
    if is_current && prepared.needs_restart {
        let text = "The kernel or another basic part is new. You can switch now, but it is complete after a restart.";
        side.append(&notice("power", "It takes a restart", text, false));
    }
    let sources = prepared.sources();
    if !sources.is_empty() {
        let section = Section::new(&side, "New sources");
        for (name, before, after) in &sources {
            let row = line(12.0);
            row.add_css_class("line");
            let name = label(name, &[]);
            name.set_hexpand(true);
            row.append(&name);
            row.append(&diff::versions(words::short(before), words::short(after)));
            section.add(&row);
        }
    }
    if !prepared.switches.is_empty() {
        let section = Section::new(&side, "Changed switches");
        for (key, value) in &prepared.switches {
            let row = line(12.0);
            row.add_css_class("line");
            let name = label(&system::title(key), &[]);
            name.set_hexpand(true);
            row.append(&name);
            row.append(&badge(&value.text(), "mild"));
            section.add(&row);
        }
    }

    let list = column(12.0);
    if !prepared.is_same {
        let changes = &prepared.changes;
        diff::section(app, &list, "Packages", changes, if super::wide() { 2 } else { 1 });
        if list.first_child().is_none() {
            let rebuilt = words::count(changes.count(Kind::Rebuilt), "package");
            let text = format!("No package has another version. {rebuilt} were only built again");
            Section::new(&list, "Packages").add(&paragraph(&text, &["dim"]));
        }
    }
    let is_new = app.presented.replace(prepared.created) != prepared.created;
    match (side.first_child().is_some(), list.first_child().is_some()) {
        (true, true) => content.append(&split(&side, &list, SIDE)),
        (true, false) => content.append(&side),
        (false, true) => content.append(&list),
        (false, false) => {}
    }
    if is_new {
        motion::rise(&head, 0);
        motion::rise(&side, 1);
        motion::rise(&list, 3);
    }
    answers(app, prepared, is_current)
}

/// How many packages are different, and what that means for the disk.
fn brings(side: &gtk::Box, prepared: &Prepared) {
    let changes = &prepared.changes;
    let mut list: Vec<(String, &str, &str)> = [
        (Kind::Updated, "~", "changed", "changed"),
        (Kind::Added, "+", "new", "added"),
        (Kind::Removed, "−", "removed", "removed"),
        (Kind::Rebuilt, "=", "built again", "quiet"),
    ]
    .into_iter()
    .map(|(kind, sign, name, class)| (format!("{sign}{}", changes.count(kind)), name, class))
    .collect();
    let growth = words::growth(changes.growth);
    list.push((if growth.is_empty() { "The same".into() } else { growth }, "on the disk", ""));
    let inside = card(12.0);
    // Beside the packages there is room for two, and above them for more.
    let columns = if super::wide() { 2 } else { 3 };
    for some in list.chunks(columns) {
        let row = gtk::Grid::builder().column_homogeneous(true).column_spacing(px(12.0)).build();
        for (at, (number, name, class)) in some.iter().enumerate() {
            let pair = figure(number, name);
            if let Some(number) = pair.first_child().filter(|_| !class.is_empty()) {
                number.add_css_class(class);
            }
            // A row that is not full keeps its columns below those of the others.
            let is_last = at + 1 == some.len();
            let span = if is_last { columns - at } else { 1 };
            row.attach(&pair, at as i32, 0, span as i32, 1);
        }
        inside.append(&row);
    }
    side.append(&titled("What it brings", None, &inside));
}

fn answers(app: &Rc<App>, prepared: &Prepared, is_current: bool) -> Bar {
    let built = format!("Built {}", words::ago(prepared.created));
    let mut bar = match () {
        () if !is_current => Bar::new("Out of date", built),
        () if prepared.is_same => Bar::new(built, ""),
        () if prepared.needs_restart => Bar::new("Complete after a restart", built),
        () => Bar::new(built, "Nothing has changed yet"),
    };
    let is_empty = prepared.is_same && prepared.sources().is_empty();
    if !is_empty {
        let asking = Rc::clone(app);
        let discard = Action::new("", "Discard", move || {
            let discarding = Rc::clone(&asking);
            let text = "Your system stays as it is. You can build it again at any time.";
            sheets::confirm(&asking, "Discard the new system?", text, "Discard", move || {
                discarding.discard()
            });
        });
        bar = bar.action(discard.quiet());
    }
    if !is_current {
        let (updates, switches) = (app.chosen_updates(), prepared.switches.clone());
        let building = Rc::clone(app);
        let build = move || building.prepare(updates.clone(), switches.clone(), Vec::new());
        return bar.action(Action::new("refresh", "Build again", build).best());
    }
    if prepared.is_same {
        let keeping = Rc::clone(app);
        let text = if is_empty { "Done" } else { "Keep the new sources" };
        return bar.action(Action::new("check", text, move || keeping.keep()).best());
    }
    let switch = |now: bool| {
        let (switching, wanted) = (Rc::clone(app), prepared.clone());
        let run = move || switching.activate(wanted.clone(), now);
        if now {
            Action::new("play", "Switch now", run)
        } else {
            Action::new("power", "Use after restart", run).short("After restart")
        }
    };
    // The best one comes last.
    let now_is_best = !prepared.needs_restart;
    bar.action(switch(!now_is_best)).action(switch(now_is_best).best())
}

pub fn figure(number: &str, name: &str) -> gtk::Box {
    let pair = column(0.0);
    pair.append(&label(number, &["figure"]));
    pair.append(&label(name, &["caption"]));
    pair
}
