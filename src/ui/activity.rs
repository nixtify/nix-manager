//! The page of a job: what is being done right now, why it did not work, and the new system before it takes over.

use std::{rc::Rc, time::Duration};

use gtk::prelude::*;

use super::{
    App, Page, diff,
    jobs::Finished,
    motion, sheets,
    stage::Stage,
    system,
    widgets::{
        Section, badge, button, card, clear, column, describe, dock, empty, icon, label, line, paragraph, px,
        scrolled, split, text_button, titled,
    },
    words,
};
use crate::engine::{
    explain::Again,
    history::Task,
    live::{ItemKind, ItemState, State, Step, StepState},
    nixlog::duration,
    prepare::Prepared,
    store::{self, Kind},
};

/// Width of the column that says what a new system brings.
const SIDE: f32 = 330.0;

/// What changes on the page while a job runs. Everything else stays.
pub struct Parts {
    stage: Stage,
    player: gtk::Box,
    /// Which step it is.
    step: gtk::Label,
    time: gtk::Label,
    bar: gtk::ProgressBar,
    part: gtk::Label,
    stop: gtk::Button,
}

pub fn fill(app: &Rc<App>, content: &gtk::Box) {
    if app.is_working() {
        running(app, content);
        update(app);
        return;
    }
    clear(content);
    app.activity.replace(None);
    let prepared = app.data.borrow().prepared.clone();
    match (&*app.finished.borrow(), prepared) {
        (Some(finished), _) => failed(app, content, finished),
        (None, Some(prepared)) => review(app, content, &prepared),
        (None, None) => {
            content.append(&empty("flake", "Nothing is going on", "Large jobs show here what they are doing"))
        }
    }
}

fn running(app: &Rc<App>, content: &gtk::Box) {
    let job = app.job.borrow();
    let Some(job) = &*job else { return };
    let mut parts = app.activity.borrow_mut();
    let old = parts.take().filter(|parts| {
        parts.stage.fits(&job.live) && content.first_child().as_ref() == Some(parts.stage.frame.upcast_ref())
    });
    let new = old.unwrap_or_else(|| {
        clear(content);
        let time: Duration = job.live.lock().steps.iter().filter_map(Step::time).sum();
        let new = Parts::new(app, &job.title, Stage::new(&job.live, time < Duration::from_secs(1)));
        content.append(&new.stage.frame);
        new
    });
    app.dock(&new.player);
    parts.replace(new);
}

impl Parts {
    /// Below the lyrics there is what a music player has there: how far it is, what it is, and a button to stop.
    fn new(app: &Rc<App>, title: &str, stage: Stage) -> Self {
        let player = column(8.0);
        let row = line(14.0);
        let [time, part] = [0.0, 1.0].map(|side| {
            let label = label("", &["mono", "quiet"]);
            label.set_xalign(side);
            label
        });
        part.set_width_chars(5);
        let bar = gtk::ProgressBar::builder().hexpand(true).valign(gtk::Align::Center).build();
        describe(&bar, "How much of the whole job is done");
        row.append(&time);
        row.append(&bar);
        row.append(&part);
        player.append(&row);
        let words = dock(title, " ");
        let step =
            words.first_child().and_then(|words| words.last_child()).and_downcast().unwrap_or_default();
        let stopping = Rc::clone(app);
        let stop = button("stop", "Stop", &[], move || stopping.stop());
        words.append(&stop);
        player.append(&words);
        Self { stage, player, step, time, bar, part, stop }
    }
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

/// Brings the page in line with the job. Runs many times in a second, so it only touches what is different.
pub fn update(app: &Rc<App>) {
    let job = app.job.borrow();
    let Some(job) = &*job else { return };
    let mut state = job.live.lock();
    state.beat();
    let parts = app.activity.borrow();
    let Some(parts) = &*parts else { return };
    if app.page.get() != Page::Activity {
        return;
    }
    if !parts.stage.fits(&job.live) {
        // The window has another shape now, or other colors.
        let app = Rc::clone(app);
        gtk::glib::idle_add_local_once(move || app.refresh());
        return;
    }
    let end = job.end.borrow();
    parts.stop.set_sensitive(!job.cancel.is_cancelled() && !state.is_critical && end.is_none());
    let all = state.steps.len();
    let at = state.steps.iter().position(|step| step.state == StepState::Active).unwrap_or(all.max(1) - 1);
    let step = match all {
        _ if end.is_some() => "Done".into(),
        1 => state.now.clone(),
        _ => format!("Step {} of {all}", at + 1),
    };
    for (label, text) in [
        (&parts.step, step),
        (&parts.time, duration(state.steps.iter().filter_map(Step::time).sum())),
        (&parts.part, format!("{} %", (state.progress() * 100.0).floor())),
    ] {
        if label.text() != text {
            label.set_label(&text);
        }
    }
    // GTK draws an empty bar much too high.
    parts.bar.set_fraction(state.progress().max(0.01));
    parts.stage.show(&state);
    drop(state);
    if let Some(end) = &*end {
        parts.stage.close(end);
    }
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
fn failed(app: &Rc<App>, content: &gtk::Box, finished: &Finished) {
    let Finished { title, task, problem, changed, live, from, .. } = finished;
    let stage = Stage::new(live, false);
    let (at, name, has_items) = {
        let mut state = live.lock();
        let failed = state.steps.iter().position(|step| step.state == StepState::Failed).unwrap_or(0);
        if let Some(step) = state.steps.get_mut(failed) {
            step.state = StepState::Failed;
        }
        stage.show(&state);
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
    let bar = dock(title, &where_it_broke);
    let (closing, page) = (Rc::clone(app), *from);
    bar.append(&text_button("Close", &["ghost"], move || dismiss(&closing, page)));
    let copying = Rc::clone(app);
    let copy = |classes: &[&str]| button("copy", "Copy", classes, move || copying.copy_report());
    let once_more = |symbol: &str, text: &str, task: Task, classes: &[&str]| {
        let trying = Rc::clone(app);
        let button = button(symbol, text, classes, move || trying.again(task.clone()));
        // A moment after the start, the program does not know yet what there is to try.
        button.set_sensitive(app.data.borrow().is_loaded);
        button
    };
    let again = |classes: &[&str]| once_more("refresh", "Try again", task.clone(), classes);
    let others = problem.source.as_ref().and_then(|source| task.without(source));
    let anyway = match problem.again {
        Again::Despite(doubt) => task.despite(doubt),
        _ => None,
    };
    let primary: &[&str] = &["primary"];
    // The last one is what helps most.
    match (problem.again, others) {
        _ if *task == Task::Unknown => bar.append(&copy(primary)),
        (Again::AfterChange, None) => {
            bar.append(&again(&[]));
            bar.append(&copy(primary));
        }
        (Again::AfterChange, Some(others)) => {
            bar.append(&copy(&[]));
            bar.append(&again(&[]));
            bar.append(&once_more("download", "Update the others", others, primary));
        }
        (_, others) => {
            bar.append(&copy(&[]));
            for (text, task) in [("Update the others", others), ("Go on anyway", anyway)] {
                if let Some(task) = task {
                    bar.append(&once_more("chevron", text, task, &[]));
                }
            }
            bar.append(&again(primary));
        }
    }
    app.dock(&bar);
}

/// The new system is built. This says what it brings, before anything happens.
fn review(app: &Rc<App>, content: &gtk::Box, prepared: &Prepared) {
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
    app.dock(&answers(app, prepared, is_current));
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

fn answers(app: &Rc<App>, prepared: &Prepared, is_current: bool) -> gtk::Box {
    let built = format!("Built {}", words::ago(prepared.created));
    let bar = match () {
        () if !is_current => dock("Out of date", &built),
        () if prepared.is_same => dock(&built, ""),
        () if prepared.needs_restart => dock("Complete after a restart", &built),
        () => dock(&built, "Nothing has changed yet"),
    };
    let is_empty = prepared.is_same && prepared.sources().is_empty();
    if !is_empty {
        let asking = Rc::clone(app);
        bar.append(&text_button("Discard", &["ghost"], move || {
            let discarding = Rc::clone(&asking);
            let text = "Your system stays as it is. You can build it again at any time.";
            sheets::confirm(&asking, "Discard the new system?", text, "Discard", move || {
                discarding.discard()
            });
        }));
    }
    if !is_current {
        let (updates, switches) = (app.chosen_updates(), prepared.switches.clone());
        let building = Rc::clone(app);
        bar.append(&button("refresh", "Build again", &["primary"], move || {
            building.prepare(updates.clone(), switches.clone(), Vec::new());
        }));
    } else if prepared.is_same {
        let keeping = Rc::clone(app);
        let text = if is_empty { "Done" } else { "Keep the new sources" };
        bar.append(&button("check", text, &["primary"], move || keeping.keep()));
    } else {
        let later = if super::narrow() { "After restart" } else { "Use after restart" };
        // The best one comes last.
        for is_best in [false, true] {
            let now = is_best != prepared.needs_restart;
            let (symbol, text) = if now { ("play", "Switch now") } else { ("power", later) };
            let classes: &[&str] = if is_best { &["primary"] } else { &[] };
            let (switching, wanted) = (Rc::clone(app), prepared.clone());
            let switch = move || switching.activate(wanted.clone(), now);
            // Three buttons only fit into a narrow window without their symbols.
            bar.append(&if super::narrow() {
                let button = text_button(text, classes, switch);
                button.add_css_class("tight");
                button
            } else {
                button(symbol, text, classes, switch)
            });
        }
    }
    bar
}

pub fn figure(number: &str, name: &str) -> gtk::Box {
    let pair = column(0.0);
    pair.append(&label(number, &["figure"]));
    pair.append(&label(name, &["caption"]));
    pair
}
