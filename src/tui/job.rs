//! A job while it runs, how it ended, and a new system that waits for a yes.

use std::time::Duration;

use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent},
    layout::Rect,
    text::{Line, Span},
};

use super::{
    app::{App, Page},
    generations,
    look::{self, BAD, DIM, GOOD, NEWS, STRONG},
    menu::{self, Menu},
};
use crate::{
    engine::{
        changed::Changed,
        explain::{Problem, guarded},
        history::{End, History, Task},
        known,
        live::{Item, ItemKind, ItemState, Live, State as Now, StepState},
        parts::Part,
        past::Past,
        prepare::Prepared,
        recorder::Recorder,
        store::{Change, Changes, Kind},
        turn::Turn,
    },
    util::Cancel,
    view::{
        jobs::{self, Job, Outcome, Way},
        system, words,
    },
};

/// How many packages in progress are shown.
const LANES: usize = 8;
/// How long the program waits for the record of a job.
const PATIENCE: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct State {
    running: Option<Running>,
    ended: Option<Ended>,
    from: usize,
}

struct Running {
    title: String,
    task: Task,
    live: Live,
    cancel: Cancel,
    recorder: Recorder,
    /// Somebody types the password.
    is_asking: bool,
    _turn: Turn,
}

/// What there is to say about a job that is over.
enum Ended {
    Failed {
        title: String,
        task: Task,
        problem: Box<Problem>,
        changed: Changed,
    },
    /// Another system runs, or will.
    Switched {
        text: String,
        is_bad: bool,
    },
}

impl State {
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub fn is_asking(&self) -> bool {
        self.running.as_ref().is_some_and(|job| job.is_asking)
    }

    pub fn is_critical(&self) -> bool {
        self.running.as_ref().is_some_and(|job| job.live.lock().is_critical)
    }

    pub fn stop(&self) {
        if let Some(job) = &self.running {
            job.cancel.cancel();
            job.live.now("Stopping");
        }
    }
}

impl App {
    /// Whether there is something to say about a job or a new system.
    pub fn has_job(&self) -> bool {
        self.job.running.is_some() || self.job.ended.is_some() || self.data.prepared.is_some()
    }

    /// Runs a job on a thread of its own.
    pub fn launch(&mut self, job: Job) {
        let Some(turn) = Turn::take() else {
            return self.tell("Nix Manager is at work somewhere else. Wait until it is done there", true);
        };
        let (cancel, live) = (Cancel::default(), Live::new(job.steps));
        let (title, task) = (job.subject.title.clone(), job.subject.task.clone());
        let recorder = Recorder::start(History::open(), self.settings.jobs.keep, job.subject.clone(), &live);
        {
            let (live, task) = (live.clone(), task.clone());
            std::thread::spawn(move || live.remember(Past::read(&History::open(), &task)));
        }
        (self.job.ended, self.job.from) = (None, 0);
        self.job.running = Some(Running {
            title,
            task,
            live: live.clone(),
            cancel: cancel.clone(),
            recorder,
            is_asking: job.needs_password,
            _turn: turn,
        });
        self.page = Page::Job;
        let (ready, ended) = (self.line(), self.line());
        std::thread::spawn(move || {
            let is_ready = || {
                ready(Box::new(|app| {
                    if let Some(job) = &mut app.job.running {
                        job.is_asking = false;
                    }
                }));
            };
            let result = guarded(|| job.run(&live, &cancel, &is_ready));
            live.finish(result.is_ok());
            ended(Box::new(move |app| app.finish(result)));
        });
    }

    fn finish(&mut self, result: anyhow::Result<Outcome>) {
        let Some(job) = self.job.running.take() else { return };
        let words = result.as_ref().ok().map(Outcome::words);
        let changed = job.recorder.changed();
        let result = result.map(|outcome| {
            let words = words.unwrap_or_default();
            self.take_in(outcome, &words);
            words
        });
        let ending = jobs::ending(result, &job.live, changed, |_| None);
        let written = job.recorder.end(ending.clone());
        // Another program can look at the record as soon as somebody hears of the end.
        let _ = guarded(|| {
            let start = std::time::Instant::now();
            while written.is_empty() && !written.is_closed() && start.elapsed() < PATIENCE {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(())
        });
        generations::forget(self);
        match ending.problem {
            Some(problem) if !matches!(job.task, Task::Pull) => {
                self.job.ended = Some(Ended::Failed {
                    title: job.title,
                    task: job.task,
                    problem: Box::new(problem),
                    changed,
                });
            }
            Some(problem) => self.tell(format!("{problem}. {}", problem.text()), true),
            None if ending.end == End::Stopped => self.tell(ending.text, ending.is_bad),
            None => {}
        }
        self.load(false);
    }

    /// Puts what came out of a job in place.
    fn take_in(&mut self, outcome: Outcome, (text, is_bad): &(String, bool)) {
        match outcome {
            Outcome::Prepared(prepared) if !prepared.is_worth_keeping() => {
                prepared.forget();
                self.data.prepared = None;
                self.tell("Nothing changes. Your system is already as the configuration says", false);
            }
            Outcome::Prepared(prepared) => {
                (self.data.prepared, self.data.is_current) = (Some(*prepared), true);
            }
            Outcome::Switched { .. } => {
                self.data.prepared = None;
                self.job.ended = Some(Ended::Switched { text: text.clone(), is_bad: *is_bad });
            }
            Outcome::Freed(_) | Outcome::Said(_) => self.tell(text.clone(), *is_bad),
        }
    }
}

pub fn draw(app: &mut App, frame: &mut Frame, area: Rect) {
    let width = usize::from(area.width).saturating_sub(4);
    let (name, aside, lines) = if let Some(job) = &app.job.running {
        let state = job.live.lock();
        let share = format!("{:.0} %", state.progress() * 100.0);
        (job.title.clone(), share, running(&state, app.beat, width))
    } else if let Some(ended) = &app.job.ended {
        match ended {
            Ended::Failed { title, problem, changed, .. } => {
                (title.clone(), "stopped".into(), failed(problem, *changed, width))
            }
            Ended::Switched { text, is_bad } => {
                ("Switch".into(), String::new(), switched(text, *is_bad, width))
            }
        }
    } else if let Some(prepared) = &app.data.prepared {
        let aside = format!("built {}", words::ago(prepared.created));
        let name = if prepared.is_same { "Nothing changes" } else { "Your new system is ready" };
        (name.into(), aside, review(prepared, app.data.is_current, width))
    } else {
        return;
    };
    let inside = look::pane(frame, area, &name, &aside);
    let from = app.job.from;
    app.job.from = from.min(look::text(frame, inside, lines, from));
}

/// The steps, what happens right now, and the packages in progress.
fn running(state: &Now, beat: usize, width: usize) -> Vec<Line<'static>> {
    let mut lines = vec![Line::default()];
    let names = state.steps.iter().map(|step| look::wide(&step.name)).max().unwrap_or(0) + 2;
    for step in &state.steps {
        let (sign, style) = match step.state {
            StepState::Waiting => (" ", DIM),
            StepState::Active => (look::turning(beat), STRONG),
            StepState::Done => ("✓", GOOD),
            StepState::Skipped => ("–", DIM),
            StepState::Failed => ("✗", BAD),
        };
        let is_long = |time: &Duration| time.as_secs() > 0;
        let time = step.time().filter(is_long).filter(|_| step.is_begun());
        let time = time.map(|time| words::short_span(time.as_secs())).unwrap_or_default();
        lines.push(Line::from(vec![
            Span::styled(format!("{sign} "), if step.state == StepState::Active { NEWS } else { style }),
            Span::styled(look::fit(&step.name, names), if step.is_begun() { style } else { DIM }),
            Span::styled(look::fit(&time, 13), DIM),
            Span::styled(look::cut(&step.result, width.saturating_sub(names + 15)), DIM),
        ]));
    }
    lines.push(Line::default());
    lines.push(look::bar(u16::try_from(width).unwrap_or(0), state.progress()));
    let (downloads, builds) = (state.count(ItemKind::Download), state.count(ItemKind::Build));
    let is_loading = downloads.0 < downloads.1;
    let now = state.pause().unwrap_or_else(|| match () {
        () if is_loading => "Downloading".into(),
        () if builds.0 < builds.1 => "Building".into(),
        () => state.now.clone(),
    });
    let left = state.past.left(state).filter(|left| left.as_secs() > 5);
    let left =
        left.map(|left| format!("about {} left", words::short_span(left.as_secs()))).unwrap_or_default();
    let now = look::fit(&now, width.saturating_sub(look::wide(&left)));
    lines.push(Line::from(vec![Span::styled(now, STRONG), Span::styled(left, DIM)]));
    let mut amounts = Vec::new();
    if is_loading {
        amounts.push(format!("{} of {} downloaded", downloads.0, downloads.1));
        if state.to_receive > 0 {
            amounts.push(words::part_of(state.received, state.to_receive, words::size));
        }
        amounts.extend(state.speed().map(words::rate));
    } else if state.received > 0 {
        amounts.push(format!("{} downloaded", words::size(state.received)));
    }
    if builds.1 > 0 {
        amounts.push(format!("{} of {} built", builds.0, builds.1));
    }
    if !amounts.is_empty() {
        lines.push(Line::styled(look::cut(&amounts.join(", "), width), DIM));
    }
    let mut active: Vec<&Item> = state.items.iter().filter(|item| item.state == ItemState::Active).collect();
    active.sort_by_key(|item| item.since);
    if !active.is_empty() {
        lines.push(Line::default());
        lines.extend(active.iter().take(LANES).map(|item| lane(item, width)));
    }
    if active.len() > LANES {
        lines.push(Line::styled(format!("and {} more", active.len() - LANES), DIM));
    }
    let bad = state.events.iter().filter(|event| event.is_bad);
    for event in bad {
        lines.push(Line::default());
        lines.extend(menu::remark(&event.text, width, true));
    }
    lines
}

/// A package in progress: its name, and how far it is or what its build does.
fn lane(item: &Item, width: usize) -> Line<'static> {
    let name = look::fit(&item.full_name(), width.min(30));
    let version = look::fit(&item.version, 14);
    let rest = width.saturating_sub(look::wide(&name) + 16);
    if item.kind == ItemKind::Build {
        let time = item.since.map_or(0, |since| since.elapsed().as_secs());
        let does = if item.phase.is_empty() { "building" } else { item.phase };
        let text = look::cut(&format!("{does}, {}", words::short_span(time)), rest);
        return Line::from(vec![Span::raw(name), Span::styled(version, DIM), Span::styled(text, NEWS)]);
    }
    let size = words::size(item.weight());
    let room = u16::try_from(rest.saturating_sub(size.len() + 2).min(30)).unwrap_or(0);
    let mut spans = vec![Span::raw(name), Span::styled(version, DIM)];
    spans.extend(look::bar(room, item.fraction()).spans);
    spans.push(Span::styled(format!("  {size}"), DIM));
    Line::from(spans)
}

fn failed(problem: &Problem, changed: Changed, width: usize) -> Vec<Line<'static>> {
    let mut lines = menu::remark(&problem.title, width, true);
    for text in [&*problem.reason, &*problem.advice] {
        if !text.is_empty() {
            lines.push(Line::default());
            lines.extend(look::wrap(text, width).into_iter().map(Line::raw));
        }
    }
    lines.push(Line::default());
    lines.extend(look::wrap(changed.sentence(), width).into_iter().map(|line| Line::styled(line, DIM)));
    if !problem.excerpt.is_empty() {
        lines.push(Line::default());
        lines.push(Line::styled("What it said", STRONG));
        lines.extend(
            problem
                .excerpt
                .lines()
                .flat_map(|line| look::wrap(line, width))
                .map(|line| Line::styled(line, DIM)),
        );
    }
    lines
}

fn switched(text: &str, is_bad: bool, width: usize) -> Vec<Line<'static>> {
    let style = if is_bad { BAD } else { GOOD };
    let mut lines: Vec<_> =
        look::wrap(text, width).into_iter().map(|line| Line::styled(line, style)).collect();
    lines.push(Line::default());
    lines.push(Line::styled("The one before is still there, under Generations.", DIM));
    lines
}

/// What the new system brings, before anything happens.
fn review(prepared: &Prepared, is_current: bool, width: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if !is_current {
        let text = "The configuration has changed since then. Build it again, so that nothing gets lost.";
        lines.extend(menu::remark(text, width, true));
    }
    lines.extend(prepared.warnings.iter().flat_map(|warning| menu::remark(warning, width, true)));
    if is_current && prepared.needs_restart {
        let text = "The kernel or another basic part is new. You can switch now, but it is complete after a restart.";
        lines.extend(menu::remark(text, width, false));
    }
    if !lines.is_empty() {
        lines.push(Line::default());
    }
    if prepared.is_same {
        let text = "The new sources lead to the system that is running already.";
        lines.extend(look::wrap(text, width).into_iter().map(Line::raw));
        return lines;
    }
    let short = |revision: &str| words::short(revision).to_string();
    let sources = prepared.sources().into_iter();
    let sources = sources.map(|(name, before, after)| (name, short(&before), short(&after)));
    let sources = sources.map(|(name, before, after)| difference("~", NEWS, &name, &before, &after, width));
    group(&mut lines, "Sources", sources.collect());
    let switches = prepared
        .switches
        .iter()
        .map(|(key, value)| difference("~", NEWS, &system::title(key), "", &value.text(), width));
    group(&mut lines, "Switches", switches.collect());
    lines.extend(changes(&prepared.changes, width));
    lines
}

fn group(lines: &mut Vec<Line<'static>>, name: &str, rows: Vec<Line<'static>>) {
    if !rows.is_empty() {
        let title =
            vec![Span::styled(name.to_string(), STRONG), Span::styled(format!("  {}", rows.len()), DIM)];
        lines.push(Line::from(title));
        lines.extend(rows);
        lines.push(Line::default());
    }
}

/// The differences between two systems, in the groups that people think in.
pub fn changes(changes: &Changes, width: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for part in Part::ALL {
        let is_here = |change: &&Change| change.kind != Kind::Rebuilt && Part::of(change) == part;
        let rows = changes.list.iter().filter(is_here).map(|change| {
            let (sign, style) = match change.kind {
                Kind::Added => ("+", GOOD),
                Kind::Removed => ("−", BAD),
                Kind::Updated | Kind::Rebuilt => ("~", NEWS),
            };
            difference(sign, style, &change.name, &change.before, &change.after, width)
        });
        group(&mut lines, part.name(), rows.collect());
    }
    if lines.is_empty() {
        lines.push(Line::styled("Every package keeps its version.", DIM));
        lines.push(Line::default());
    }
    let mut rest = Vec::new();
    let rebuilt = changes.count(Kind::Rebuilt);
    if rebuilt > 0 {
        rest.push(format!("{} built again with the same version", words::count(rebuilt, "package")));
    }
    if changes.settings > 0 {
        rest.push(format!("{} changed", words::count(changes.settings, "settings file")));
    }
    let growth = words::growth(changes.growth);
    if !growth.is_empty() {
        rest.push(growth);
    }
    lines.extend(look::wrap(&rest.join(", "), width).into_iter().map(|line| Line::styled(line, DIM)));
    lines
}

fn difference(
    sign: &'static str,
    style: ratatui::style::Style,
    name: &str,
    before: &str,
    after: &str,
    width: usize,
) -> Line<'static> {
    let name = look::fit(name, 28.min(width / 2));
    let rest = width.saturating_sub(look::wide(&name) + 4);
    let versions = match (before, after) {
        ("", one) | (one, "") => one.to_string(),
        (before, after) => format!("{before} → {after}"),
    };
    let versions = look::cut(&versions, rest);
    Line::from(vec![
        Span::styled(format!("{sign} "), style),
        Span::raw(name),
        Span::styled(format!("  {versions}"), DIM),
    ])
}

/// The ways to go on after a failure.
fn ways(app: &App) -> Vec<Way> {
    match &app.job.ended {
        Some(Ended::Failed { task, problem, .. }) => jobs::ways(task, problem, app.data.home.lists()),
        _ => Vec::new(),
    }
}

/// Next to its key, the text of a button begins with a small letter like all others.
fn small(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().into_iter().flat_map(char::to_lowercase).chain(letters).collect()
}

pub fn hints(app: &App) -> Vec<(&'static str, String)> {
    let hints: &[(&'static str, &str)] = match &app.data.prepared {
        _ if app.job.is_running() && app.job.is_critical() => &[],
        _ if app.job.is_running() => &[("s", "stop")],
        _ if app.job.ended.is_some() => {
            let ways = ways(app);
            let hints = ["Enter", "2", "3", "4"].into_iter().zip(ways.iter().map(|way| small(&way.text())));
            return hints.chain([("Esc", "close".into())]).collect();
        }
        None => &[],
        Some(_) if !app.data.is_current => &[("Enter", "build again"), ("x", "discard")],
        Some(prepared) if prepared.is_same => &[("Enter", "keep the new sources"), ("x", "discard")],
        Some(_) => {
            &[("Enter", "switch now"), ("n", "use it after a restart"), ("x", "discard"), ("↑↓", "more")]
        }
    };
    hints.iter().map(|(key, text)| (*key, (*text).into())).collect()
}

pub fn key(app: &mut App, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => app.job.from = app.job.from.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') => app.job.from += 1,
        KeyCode::PageUp => app.job.from = app.job.from.saturating_sub(10),
        KeyCode::PageDown => app.job.from += 10,
        KeyCode::Home => app.job.from = 0,
        _ if app.job.is_running() => {
            if key.code == KeyCode::Char('s') && !app.job.is_critical() {
                app.job.stop();
                return true;
            }
            return false;
        }
        _ if app.job.ended.is_some() => return after(app, key),
        _ => return answer(app, key),
    }
    true
}

/// The job is over, and somebody has seen it.
fn after(app: &mut App, key: KeyEvent) -> bool {
    let ways = ways(app);
    let way = match key.code {
        KeyCode::Esc => None,
        KeyCode::Enter => ways.into_iter().next(),
        KeyCode::Char(number @ '2'..='4') => match ways.into_iter().nth(number as usize - '1' as usize) {
            None => return false,
            way => way,
        },
        _ => return false,
    };
    app.job.ended = None;
    match way {
        Some(Way::Around(detour)) => app.go_around(detour),
        Some(Way::Others(task) | Way::Anyway(task) | Way::Again(task)) => app.order(task),
        None => app.go_to(Page::Programs),
    }
    true
}

/// What somebody wants with the new system.
fn answer(app: &mut App, key: KeyEvent) -> bool {
    let Some(prepared) = app.data.prepared.clone() else { return false };
    let activate = |now| Task::Activate { system: prepared.system.clone(), now };
    match key.code {
        KeyCode::Enter if !app.data.is_current => {
            // The new one takes over everything that this one has changed.
            let task = jobs::preparing(Default::default(), &app.data, app.draft.now());
            app.order(task);
        }
        KeyCode::Enter if prepared.is_same => {
            app.data.prepared = None;
            app.background(
                move || prepared.keep(),
                |app, result| {
                    match result {
                        Ok(()) => app.tell("The new sources are kept", false),
                        Err(error) => {
                            let problem = Problem::of(&error);
                            app.tell(format!("{problem}. {}", problem.text()), true);
                        }
                    }
                    app.load(false);
                },
            );
        }
        KeyCode::Enter => app.order(activate(true)),
        KeyCode::Char('n') if app.data.is_current && !prepared.is_same => app.order(activate(false)),
        KeyCode::Char('x') => {
            let text = "Your system stays as it is. You can build it again at any time.";
            app.menu = Some(Menu::confirm("Discard the new system?", text, "Discard", discard));
        }
        _ => return false,
    }
    true
}

fn discard(app: &mut App) {
    let Some(prepared) = app.data.prepared.take() else { return };
    app.background(
        move || prepared.discard(),
        |app, result| {
            match result {
                Ok(others) if others.is_empty() => app.tell("Discarded. Your system stays as it is", false),
                Ok(others) => {
                    let names = known::names(&others);
                    app.tell(format!("Discarded, but {names} has other changes and stays as it is"), true);
                }
                Err(error) => app.tell(format!("{error:#}"), true),
            }
            app.load(false);
        },
    );
}
