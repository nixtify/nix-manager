//! The page of a job: what is being done right now, what came out of it, and the new system before it takes over.

use std::rc::Rc;

use gtk::{Align, prelude::*};

use super::{
    App, Page,
    crystal::{Crystal, Mode},
    jobs::Finished,
    look, sheets, updates,
    widgets::{
        badge, button, card, clear, column, copy_text, empty, icon, label, line, paragraph, px, sides,
        text_button,
    },
    words,
};
use crate::engine::{
    explain::Problem,
    live::{ItemKind, ItemState, State, Step, StepState},
    nixlog::duration,
    prepare::Prepared,
    store::Kind,
};

/// How many packages are shown by name while they are worked on.
const LANES: usize = 5;

/// What changes on the page while a job runs. Everything else stays, so that nothing flickers.
pub struct Parts {
    crystal: Crystal,
    now: gtk::Label,
    steps: Vec<gtk::Box>,
    states: std::cell::RefCell<Vec<StepState>>,
    figures: Vec<(gtk::Box, gtk::Label, gtk::Label)>,
    lanes: Vec<Lane>,
    bar: gtk::ProgressBar,
    events: gtk::Box,
    told: std::cell::Cell<usize>,
    side: gtk::Box,
    stop: gtk::Button,
}

struct Lane {
    row: gtk::Box,
    name: gtk::Label,
    version: gtk::Label,
    detail: gtk::Label,
    bar: gtk::ProgressBar,
}

pub fn fill(app: &Rc<App>, content: &gtk::Box) {
    clear(content);
    app.activity.replace(None);
    if app.is_working() {
        running(app, content);
        update(app);
        return;
    }
    let prepared = app.data.borrow().prepared.clone();
    let finished = app.finished.borrow();
    match (&*finished, prepared) {
        (Some(Finished { title, result: Err(problem), live }), _) => {
            failed(app, content, title, problem, &live.lock())
        }
        (_, Some(prepared)) => review(app, content, &prepared),
        (Some(Finished { result: Ok(text), live, .. }), None) => done(app, content, text, &live.lock()),
        (None, None) => {
            content.append(&empty("flake", "Nothing is going on", "Large jobs show here what they are doing"))
        }
    }
}

fn running(app: &Rc<App>, content: &gtk::Box) {
    let job = app.job.borrow();
    let Some(job) = &*job else { return };
    let top = line(12.0);
    let words = column(4.0);
    words.set_hexpand(true);
    words.append(&paragraph(&job.title, &["title"]));
    let now = label("", &["dim"]);
    words.append(&now);
    top.append(&words);
    let stopping = Rc::clone(app);
    let stop = button("stop", "Stop", &["ghost"], move || stopping.stop());
    stop.set_valign(Align::Start);
    top.append(&stop);
    content.append(&top);

    let bar = gtk::ProgressBar::builder().valign(Align::Start).build();
    content.append(&bar);

    let rail = line(8.0);
    rail.add_css_class("sides");
    rail.set_homogeneous(true);
    super::widgets::set_narrow(rail.upcast_ref(), super::narrow());
    let steps: Vec<gtk::Box> = job.live.lock().steps.iter().map(|step| step_row(step, &rail)).collect();
    content.append(&rail);

    let body = sides(24.0);
    let crystal = Crystal::new();
    crystal.set_vexpand(true);
    crystal.set_hexpand(true);
    crystal.set_margin_top(px(12.0));
    crystal.set_margin_bottom(px(12.0));
    body.append(&crystal);

    let side = column(12.0);
    side.set_valign(Align::Center);
    let numbers = line(24.0);
    let figures = (0..3)
        .map(|_| {
            let pair = column(0.0);
            let (figure, name) = (label("", &["figure"]), label("", &["caption"]));
            pair.append(&figure);
            pair.append(&name);
            pair.set_visible(false);
            numbers.append(&pair);
            (pair, figure, name)
        })
        .collect();
    side.append(&numbers);
    let lanes = (0..LANES)
        .map(|_| {
            let lane = Lane::new();
            side.append(&lane.row);
            lane
        })
        .collect();
    let events = column(6.0);
    side.append(&events);
    // Only there when it has something to say. Until then the picture has all the room.
    side.set_visible(false);
    body.append(&side);
    content.append(&body);

    app.activity.replace(Some(Parts {
        crystal,
        now,
        steps,
        states: std::cell::RefCell::default(),
        figures,
        lanes,
        bar,
        events,
        told: std::cell::Cell::new(0),
        side,
        stop,
    }));
}

fn step_row(step: &Step, rail: &gtk::Box) -> gtk::Box {
    let row = line(10.0);
    row.add_css_class("step");
    row.append(&icon(step.symbol));
    let name = label(step.name, &[]);
    name.set_hexpand(true);
    row.append(&name);
    row.append(&label("", &["caption", "version"]));
    rail.append(&row);
    row
}

impl Lane {
    fn new() -> Self {
        let row = column(4.0);
        row.add_css_class("lane");
        let words = line(8.0);
        let (name, version) = (label("", &[]), label("", &["caption", "version"]));
        let detail = label("", &["caption", "version"]);
        detail.set_hexpand(true);
        detail.set_xalign(1.0);
        for part in [&name, &version, &detail] {
            words.append(part);
        }
        let bar = gtk::ProgressBar::new();
        row.append(&words);
        row.append(&bar);
        row.set_opacity(0.0);
        Self { row, name, version, detail, bar }
    }
}

/// What is being done right now, in one line.
pub fn sentence(state: &State) -> String {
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
    let parts = app.activity.borrow();
    let Some(parts) = &*parts else { return };
    let job = app.job.borrow();
    let Some(job) = &*job else { return };
    let state = job.live.lock();
    parts.stop.set_sensitive(!job.cancel.is_cancelled() && !state.is_critical);
    parts.now.set_label(&sentence(&state));
    // GTK draws an empty bar much too high.
    parts.bar.set_fraction(state.progress().max(0.01));

    let states: Vec<StepState> = state.steps.iter().map(|step| step.state).collect();
    if *parts.states.borrow() != states {
        for (step, row) in state.steps.iter().zip(&parts.steps) {
            for (class, wanted) in
                [("active", StepState::Active), ("done", StepState::Done), ("failed", StepState::Failed)]
            {
                if step.state == wanted { row.add_css_class(class) } else { row.remove_css_class(class) }
            }
        }
        parts.states.replace(states);
    }
    for (step, row) in state.steps.iter().zip(&parts.steps) {
        if let Some(time) = row.last_child().and_downcast::<gtk::Label>() {
            time.set_label(&match step.state {
                StepState::Waiting => String::new(),
                StepState::Skipped => "Not needed".into(),
                _ => step.time().filter(|time| time.as_secs() > 0).map(duration).unwrap_or_default(),
            });
        }
    }
    if !state.items.is_empty() || !state.events.is_empty() {
        parts.side.set_visible(true);
    }
    picture(parts, &state);
    figures(parts, &state);
    lanes(parts, &state);
    if parts.told.get() != state.events.len() {
        parts.told.set(state.events.len());
        clear(&parts.events);
        for event in state.events.iter().rev().take(4).rev() {
            let row = line(10.0);
            row.append(&icon(event.symbol));
            row.append(&paragraph(&event.text, &["caption"]));
            if event.is_bad {
                row.add_css_class("bad");
            }
            parts.events.append(&row);
        }
    }
}

fn picture(parts: &Parts, state: &State) {
    let is_cleaning = state.items.first().is_some_and(|item| item.kind == ItemKind::Delete);
    let name = state.active_step().map(|step| step.name).unwrap_or_default();
    let mode = match name {
        _ if is_cleaning => Mode::Melting(state.fraction.unwrap_or(0.0)),
        "Look around" | "Compare" | "Switch" => Mode::Shining,
        "Password" => Mode::Done,
        _ if !state.items.is_empty() => Mode::Growing,
        _ => Mode::Looking,
    };
    if mode == Mode::Growing {
        parts.crystal.show(&state.items);
    }
    parts.crystal.set_mode(mode);
}

fn figures(parts: &Parts, state: &State) {
    let mut list: Vec<(String, String)> = Vec::new();
    // The first seconds say nothing about how fast it will be.
    let is_loading = state.active_step().and_then(Step::time).is_some_and(|time| time.as_secs() >= 3);
    let (fetched, fetches) = state.count(ItemKind::Download);
    let (built, builds) = state.count(ItemKind::Build);
    if fetches > 0 {
        list.push((format!("{fetched} / {fetches}"), "downloaded".into()));
    }
    if builds > 0 {
        list.push((format!("{built} / {builds}"), "built".into()));
    }
    if let Some(speed) = state.speed().filter(|speed| is_loading && *speed > 1000.0 && fetched < fetches) {
        let left = state.to_receive.saturating_sub(state.received) as f64 / speed;
        let time = match left as u64 {
            0..5 => "almost there".to_string(),
            seconds => format!("about {} left", duration(std::time::Duration::from_secs(seconds))),
        };
        list.push((format!("{}/s", words::size(speed as u64)), time));
    }
    let deleted = state.count(ItemKind::Delete).0;
    if deleted > 0 {
        list.push((deleted.to_string(), "parts deleted".into()));
        list.push((words::size(state.received), "freed".into()));
    }
    for (at, (pair, figure, name)) in parts.figures.iter().enumerate() {
        pair.set_visible(at < list.len());
        if let Some((number, text)) = list.get(at) {
            figure.set_label(number);
            name.set_label(text);
        }
    }
}

fn lanes(parts: &Parts, state: &State) {
    let mut active: Vec<_> = state
        .items
        .iter()
        .filter(|item| item.state == ItemState::Active && item.kind != ItemKind::Delete)
        // What is over in a blink would only make the list jump.
        .filter(|item| item.since.is_some_and(|since| since.elapsed().as_millis() > 250))
        .collect();
    // The largest ones take the longest, so these lines stay where they are for a while.
    active.sort_by_key(|item| (item.kind != ItemKind::Build, std::cmp::Reverse(item.size), item.since));
    for (at, lane) in parts.lanes.iter().enumerate() {
        // Room for all of them from the first one on, so that nothing jumps later.
        lane.row.set_visible(!state.items.is_empty());
        let Some(item) = active.get(at) else {
            lane.row.set_opacity(0.0);
            continue;
        };
        lane.row.set_opacity(1.0);
        lane.name.set_label(&item.name);
        lane.version.set_label(&item.version);
        if item.kind == ItemKind::Build {
            lane.row.add_css_class("build");
            let time = item.since.map(|since| duration(since.elapsed())).unwrap_or_default();
            let phase = if item.phase.is_empty() { "Building" } else { item.phase };
            lane.detail.set_label(&format!("{phase}  ·  {time}"));
            if look().animations { lane.bar.pulse() } else { lane.bar.set_fraction(0.5) }
        } else {
            lane.row.remove_css_class("build");
            lane.detail.set_label(&if item.size > 0 { words::size(item.size) } else { String::new() });
            lane.bar.set_fraction(item.fraction().max(0.01));
        }
    }
}

fn dismiss(app: &Rc<App>, page: Page) {
    app.finished.replace(None);
    app.hush();
    app.go(page);
}

fn done(app: &Rc<App>, content: &gtk::Box, text: &str, state: &State) {
    let crystal = Crystal::new();
    crystal.set_mode(Mode::Done);
    crystal.set_height_request(px(300.0));
    crystal.set_margin_top(px(32.0));
    content.append(&crystal);
    let words = column(6.0);
    let title = paragraph(text, &["title"]);
    let time: std::time::Duration = state.steps.iter().filter_map(Step::time).sum();
    let caption = paragraph(&format!("It took {}", duration(time)), &["dim"]);
    for label in [&title, &caption] {
        label.set_xalign(0.5);
        label.set_justify(gtk::Justification::Center);
        words.append(label);
    }
    content.append(&words);
    for event in state.events.iter().filter(|event| event.is_bad) {
        content.append(&notice("alert", &event.text, "", true));
    }
    let actions = line(8.0);
    actions.set_halign(Align::Center);
    let closing = Rc::clone(app);
    actions.append(&button("check", "Good", &["primary"], move || dismiss(&closing, Page::Overview)));
    if app.data.borrow().needs_restart || text.contains("next start") {
        actions.append(&restart_button(app));
    }
    content.append(&actions);
}

pub fn restart_button(app: &Rc<App>) -> gtk::Button {
    let asking = Rc::clone(app);
    button("power", "Restart now", &[], move || {
        let restarting = Rc::clone(&asking);
        let text = "Everything that is open closes. Save your work first.";
        sheets::confirm(&asking, "Restart the computer?", text, "Restart", move || restarting.restart());
    })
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

fn failed(app: &Rc<App>, content: &gtk::Box, title: &str, problem: &Problem, state: &State) {
    let words = column(4.0);
    words.append(&label(title, &["dim"]));
    words.append(&paragraph(&problem.title, &["title", "bad"]));
    if !problem.advice.is_empty() {
        words.append(&paragraph(&problem.advice, &[]));
    }
    content.append(&words);

    let rail = line(8.0);
    rail.add_css_class("sides");
    rail.set_homogeneous(true);
    super::widgets::set_narrow(rail.upcast_ref(), super::narrow());
    for step in &state.steps {
        let row = step_row(step, &rail);
        match step.state {
            StepState::Done => row.add_css_class("done"),
            StepState::Failed => row.add_css_class("failed"),
            _ => {}
        }
    }
    content.append(&rail);

    if !problem.excerpt.is_empty() {
        let details = card(8.0);
        details.append(&label("What it said", &["section"]));
        let text = paragraph(&problem.excerpt, &["excerpt"]);
        text.set_selectable(true);
        details.append(&text);
        content.append(&details);
    }
    let actions = line(8.0);
    if let Some(again) = app.again.borrow().clone() {
        let trying = Rc::clone(app);
        actions.append(&button("refresh", "Try again", &["primary"], move || again(&trying)));
    }
    let whole = [title, &problem.title, &problem.advice, "", &problem.excerpt].join("\n");
    let copying = Rc::clone(app);
    actions.append(&button("copy", "Copy", &[], move || {
        copy_text(&whole);
        copying.tell("Copied", false);
    }));
    let closing = Rc::clone(app);
    actions.append(&text_button("Close", &["ghost"], move || dismiss(&closing, Page::Overview)));
    content.append(&actions);
}

/// The new system is built. This says what it brings, before anything happens.
fn review(app: &Rc<App>, content: &gtk::Box, prepared: &Prepared) {
    let is_current = app.data.borrow().is_current;
    let changes = &prepared.changes;
    let words = column(4.0);
    let title = if prepared.is_same { "Nothing changes" } else { "Your new system is ready" };
    words.append(&paragraph(title, &["title"]));
    let mut parts = vec![format!("Built {}", words::ago(prepared.created))];
    if !prepared.updated.is_empty() {
        parts.push(format!("with new {}", prepared.updated.join(", ")));
    }
    if !prepared.switches.is_empty() {
        parts.push(words::count(prepared.switches.len(), "changed switch").replace("switchs", "switches"));
    }
    words.append(&paragraph(&parts.join("  ·  "), &["dim"]));
    content.append(&words);

    if !is_current {
        let text = "Build it again, so that nothing you changed gets lost.";
        content.append(&notice("alert", "The configuration has changed since then", text, true));
    } else if prepared.needs_restart {
        let text = "The kernel or another basic part is new. You can switch now, but it is complete after a restart.";
        content.append(&notice("power", "This needs a restart to take full effect", text, false));
    }

    let actions = line(8.0);
    if !is_current {
        let (updates, switches) = (app.chosen_updates(), prepared.switches.clone());
        let building = Rc::clone(app);
        actions.append(&button("refresh", "Build again", &["primary"], move || {
            building.prepare(updates.clone(), switches.clone());
        }));
    } else if prepared.is_same {
        let keeping = Rc::clone(app);
        actions.append(&button("check", "Good", &["primary"], move || keeping.keep()));
    } else {
        let choices = [(true, "play", "Switch now"), (false, "power", "Use after restart")];
        for (now, symbol, text) in choices {
            let is_best = now != prepared.needs_restart;
            let (switching, wanted) = (Rc::clone(app), prepared.clone());
            let classes: &[&str] = if is_best { &["primary"] } else { &[] };
            let choice = button(symbol, text, classes, move || switching.activate(wanted.clone(), now));
            // The best one comes first.
            if is_best { actions.prepend(&choice) } else { actions.append(&choice) }
        }
    }
    if !prepared.is_same {
        let asking = Rc::clone(app);
        actions.append(&text_button("Discard", &["ghost"], move || {
            let discarding = Rc::clone(&asking);
            let text = "Your system stays as it is. You can build it again at any time.";
            sheets::confirm(&asking, "Discard the new system?", text, "Discard", move || {
                discarding.discard()
            });
        }));
    }
    content.append(&actions);
    if prepared.is_same {
        return;
    }

    let numbers = line(24.0);
    for (kind, name) in [
        (Kind::Updated, "updated"),
        (Kind::Added, "new"),
        (Kind::Removed, "removed"),
        (Kind::Rebuilt, "only built again"),
    ] {
        let count = changes.count(kind);
        if count > 0 {
            numbers.append(&figure(&count.to_string(), name));
        }
    }
    let growth = words::growth(changes.growth);
    if !growth.is_empty() {
        numbers.append(&figure(&growth, "on the disk"));
    }
    content.append(&numbers);

    if !prepared.switches.is_empty() {
        let section = super::widgets::Section::new(content, "Switches");
        for (key, value) in &prepared.switches {
            let row = super::widgets::row("switches", &super::system::title(key), "");
            row.append(&badge(&value.text(), "mild"));
            section.add(&row);
        }
    }
    updates::changes_section(app, content, "What changes", changes);
}

pub fn figure(number: &str, name: &str) -> gtk::Box {
    let pair = column(0.0);
    pair.append(&label(number, &["figure"]));
    pair.append(&label(name, &["caption"]));
    pair
}
