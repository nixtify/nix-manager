//! Every version of the system that is still there: go to one, or delete old ones and clean up.

use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};

use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent},
    layout::Rect,
    text::{Line, Span},
};

use super::{
    app::App,
    job,
    list::{List, Row},
    look::{self, DIM, GOOD, NEWS, STRONG},
    menu::{Answer, Menu},
};
use crate::{
    engine::{
        explain::Problem,
        generations::{self, Generation},
        history::Task,
        store::Changes,
        usage::Store,
    },
    view::words,
};

const LIST: u16 = 62;
pub const NARROW: u16 = 84;

#[derive(Default)]
pub struct State {
    list: List,
    marked: BTreeSet<u32>,
    /// What each generation changed. Nothing as long as somebody looks.
    changes: HashMap<u32, Option<Result<Changes, Problem>>>,
    /// What is in the store and who needs it.
    store: Option<Arc<Store>>,
    is_weighing: bool,
    from: usize,
}

/// Finds out how much room everything takes, once somebody wants to see it.
pub fn open(app: &mut App) {
    if app.generations.store.is_some() || app.generations.is_weighing || app.job.is_running() {
        return;
    }
    app.generations.is_weighing = true;
    let list = app.data.generations.clone();
    app.background(
        move || {
            let store = Store::read(&list)?;
            let usage = store.usage();
            Ok((Arc::new(store), usage))
        },
        |app, result| {
            app.generations.is_weighing = false;
            if let Ok((store, usage)) = result {
                app.generations.store = Some(store);
                app.data.usage = usage;
            }
        },
    );
}

/// The store has changed.
pub fn forget(app: &mut App) {
    app.generations = State { list: std::mem::take(&mut app.generations.list), ..State::default() };
}

fn chosen(app: &App) -> Option<&Generation> {
    let number: u32 = app.generations.list.chosen.as_ref()?.parse().ok()?;
    app.data.generations.iter().find(|one| one.number == number)
}

pub fn draw(app: &mut App, frame: &mut Frame, area: Rect) {
    let [left, right] = look::sides(area, LIST, NARROW, app.shows_details);
    if let Some(left) = left {
        draw_list(app, frame, left);
    }
    if let Some(right) = right {
        draw_details(app, frame, right);
    }
}

fn draw_list(app: &mut App, frame: &mut Frame, area: Rect) {
    let marked = &app.generations.marked;
    let aside = match (marked.len(), &app.data.disk) {
        (count @ 1.., _) => {
            let freed = app.generations.store.as_ref();
            let freed = freed.map(|store| store.freed(&|number| marked.contains(&number)));
            let freed = freed.map(|bytes| format!(", {}", words::size(bytes))).unwrap_or_default();
            format!("{count} marked{freed}")
        }
        (0, Some(disk)) => format!("{} free on the disk", words::size(disk.left)),
        (0, None) => String::new(),
    };
    let inside = look::pane(frame, area, "Generations", &aside);
    let is_wide = inside.width > 56;
    let rows: Vec<Row> = app
        .data
        .generations
        .iter()
        .map(|one| {
            let mark = if marked.contains(&one.number) { "x " } else { "  " };
            let state = match one {
                Generation { is_running: true, .. } => Span::styled("running", GOOD),
                Generation { is_next: true, .. } => Span::styled("next start", NEWS),
                Generation { is_booted: true, .. } => Span::styled("started with", DIM),
                _ => Span::default(),
            };
            let mut line = vec![
                Span::styled(mark, NEWS),
                Span::raw(format!("{:>4}  ", one.number)),
                Span::raw(look::fit(&words::moment(one.created), 17)),
            ];
            if is_wide {
                line.push(Span::styled(look::cut(&words::version(&one.version), 24), DIM));
            }
            Row::new(one.number.to_string(), Line::from(line), state)
        })
        .collect();
    if rows.is_empty() {
        let line = Line::styled(if app.data.is_loaded { "This system has no generations." } else { "" }, DIM);
        app.generations.list.set(&[]);
        return frame.render_widget(line, inside);
    }
    app.generations.list.draw(frame, inside, &rows);
}

fn draw_details(app: &mut App, frame: &mut Frame, area: Rect) {
    let inside = look::pane(frame, area, "What it changed", "");
    let Some(one) = chosen(app).cloned() else { return };
    let mut lines = vec![
        Line::from(vec![
            Span::styled(format!("Generation {}", one.number), STRONG),
            Span::styled(format!("  {}", words::date(one.created)), DIM),
        ]),
        Line::styled(format!("NixOS {}, Linux {}", one.version, one.kernel), DIM),
        Line::default(),
    ];
    let list = &app.data.generations;
    let before = list.iter().find(|other| other.number < one.number).cloned();
    match (before, app.generations.changes.get(&one.number)) {
        (None, _) => lines.push(Line::styled("The first one that is still there.", DIM)),
        (Some(before), None) => {
            app.generations.changes.insert(one.number, None);
            let pair = [(one.number, before.path, one.path.clone())];
            let next = list.windows(2);
            let all: Vec<_> =
                next.map(|two| (two[0].number, two[1].path.clone(), two[0].path.clone())).collect();
            app.background(
                move || {
                    let mut answer = None;
                    generations::compare(&pair, &all, |_, changes| {
                        answer = Some(changes);
                        true
                    });
                    answer.unwrap_or_else(|| Ok(Changes::default()))
                },
                move |app, changes| {
                    let changes = changes.map_err(|error| Problem::of(&error));
                    app.generations.changes.insert(one.number, Some(changes));
                },
            );
        }
        (_, Some(None)) => lines.push(Line::styled("Looking", DIM)),
        (_, Some(Some(Err(problem)))) => lines.push(Line::styled(problem.title.clone(), DIM)),
        (_, Some(Some(Ok(changes)))) => lines.extend(job::changes(changes, inside.width.into())),
    }
    let from = app.generations.from;
    app.generations.from = from.min(look::text(frame, inside, lines, from));
}

pub fn hints(app: &App) -> Vec<(&'static str, &'static str)> {
    if app.data.generations.is_empty() {
        return Vec::new();
    }
    let delete = if app.generations.marked.is_empty() { "delete" } else { "delete the marked" };
    vec![("Enter", "go to it"), ("Space", "mark"), ("o", "mark old ones"), ("d", delete), ("g", "clean up")]
}

pub fn key(app: &mut App, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Enter => go(app),
        KeyCode::Char(' ') => {
            let Some(one) = chosen(app) else { return true };
            let number = one.number;
            if one.is_protected() {
                app.tell("This one is in use, so it stays", false);
            } else if !app.generations.marked.remove(&number) {
                app.generations.marked.insert(number);
            }
        }
        KeyCode::Char('o') => {
            let keep = app.settings.generations.keep;
            let old = generations::older_than(&app.data.generations, keep as usize);
            if old.is_empty() {
                app.tell(format!("Nothing is older than the newest {keep}"), false);
            }
            app.generations.marked = if app.generations.marked == old { BTreeSet::new() } else { old };
        }
        KeyCode::Char('d') => delete(app),
        KeyCode::Char('g') => clean_up(app),
        KeyCode::Char('J') => app.generations.from += 5,
        KeyCode::Char('K') => app.generations.from = app.generations.from.saturating_sub(5),
        _ => {
            app.generations.from = 0;
            return app.generations.list.key(key);
        }
    }
    true
}

fn go(app: &mut App) {
    let Some(one) = chosen(app) else { return };
    let number = one.number;
    let mut answers = Vec::new();
    if !one.is_running {
        answers.push(Answer::new("now", "Switch to it now", "The programs that run stay open"));
    }
    if !one.is_next {
        answers.push(Answer::new("boot", "Use it from the next start on", ""));
    }
    if !one.is_protected() {
        answers.push(Answer::new("delete", "Delete it", ""));
    }
    if answers.is_empty() {
        return app.tell("It is running, and the computer starts with it", false);
    }
    app.menu = Some(Menu::choose(format!("Generation {number}"), answers, move |app, name| match name {
        "delete" => ask_to_delete(app, vec![number]),
        when => app.order(Task::GoTo { number, now: when == "now" }),
    }));
}

fn delete(app: &mut App) {
    let marked: Vec<u32> = app.generations.marked.iter().copied().collect();
    let numbers = match chosen(app) {
        _ if !marked.is_empty() => marked,
        Some(one) if !one.is_protected() => vec![one.number],
        Some(_) => return app.tell("This one is in use, so it stays", false),
        None => return,
    };
    ask_to_delete(app, numbers);
}

fn ask_to_delete(app: &mut App, numbers: Vec<u32>) {
    let title = match numbers.as_slice() {
        [number] => format!("Delete generation {number}?"),
        many => format!("Delete {}?", words::count(many.len(), "generation")),
    };
    let text = "Nobody can go back to it after that. The room is free again after a clean-up.";
    let order = move |app: &mut App| app.order(Task::Delete { numbers });
    app.menu = Some(Menu::confirm(title, text, "Delete", order));
}

fn clean_up(app: &mut App) {
    let text = "Everything in the store goes that no generation and no program needs.";
    let free = match &app.generations.store {
        Some(_) => format!("That frees about {}.", words::size(app.data.usage.free)),
        None => "How much that frees is not worked out yet.".into(),
    };
    let order = |app: &mut App| app.order(Task::CleanUp);
    app.menu = Some(Menu::confirm("Clean up?", format!("{text} {free}"), "Clean up", order));
}
