//! The sources of the configuration: what is new, and which of them the next update takes.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent},
    layout::Rect,
    text::{Line, Span},
};

use super::{
    app::App,
    list::{List, Row},
    look::{self, BAD, DIM, GOOD, NEWS, STRONG},
};
use crate::{
    engine::{
        check::{self, Check, State as Found},
        commits::Way,
        explain::Problem,
        history::Task,
        index::Index,
        preview,
        pull::{self, Commit, Remote},
    },
    view::{jobs, words},
};

const LIST: u16 = 62;
pub const NARROW: u16 = 84;
/// The key of the row for commits of the configuration itself. No source is called that.
const OWN: &str = "/own";
/// How many commits of a source are asked for at the end of a long way.
const COMMITS: usize = 8;

#[derive(Default)]
pub struct State {
    list: List,
    /// Sources with something new that the next update leaves out.
    left_out: BTreeSet<String>,
    is_checking: bool,
    /// What happened in a source, by its name and new revision.
    ways: HashMap<(String, String), Option<Result<Way, Problem>>>,
    /// The chosen sources, and what they bring in a few words.
    brings: Option<(BTreeMap<String, String>, String)>,
}

/// The sources that the next update takes, with their new revisions.
fn chosen(app: &App) -> BTreeMap<String, String> {
    let left_out = &app.updates.left_out;
    app.data.news().into_iter().filter(|(name, _)| !left_out.contains(name)).collect()
}

/// Asks all sources for something new.
pub fn check(app: &mut App) {
    if app.updates.is_checking || !app.data.is_loaded {
        return;
    }
    app.updates.is_checking = true;
    let source = app.settings.programs.address();
    let (place, channels) = (app.data.place.clone(), app.data.channels(source.as_deref()));
    let mut origins: Vec<_> = app.data.watched().map(|input| input.origin.clone()).collect();
    origins.extend(app.data.programs.iter().map(|one| one.origin.clone()));
    app.background(
        move || {
            std::thread::scope(|scope| {
                let commits = scope.spawn(|| place.as_ref().map_or(Ok(()), pull::fetch));
                let check = Check::run(&origins);
                Ok((check, commits.join().unwrap_or(Ok(()))))
            })
        },
        move |app, result| {
            app.updates.is_checking = false;
            match result {
                Err(error) => app.tell(format!("Nobody could be asked: {error}"), true),
                Ok((check, _)) if !check.has_answers() && !check.failed.is_empty() => {
                    app.tell("No answer from any source. Is there a connection to the internet?", true);
                }
                Ok((_, Err(error))) => {
                    let title = Problem::of(&error).title;
                    app.tell(
                        format!("Whether your configuration has new commits is not known. {title}"),
                        true,
                    );
                }
                Ok(_) => {}
            }
            app.load(false);
            app.background(
                move || {
                    // One that does not work does not keep the others from it.
                    let results: Vec<_> = channels.iter().map(|channel| Index::update(channel)).collect();
                    results.into_iter().try_for_each(|result| result.map(drop))
                },
                |app, result| {
                    app.updates.brings = None;
                    if let Err(error) = result {
                        let title = Problem::of(&error).title;
                        app.tell(format!("The list of packages is an old one. {title}"), true);
                    }
                    app.load(false);
                },
            );
        },
    );
}

/// Guesses what the chosen sources bring, as far as the list of packages knows.
fn guess(app: &mut App) {
    let updates = chosen(app);
    if app.updates.brings.as_ref().is_some_and(|(known, _)| *known == updates) {
        return;
    }
    let Some(installed) = app.installed.clone() else { return };
    app.updates.brings = Some((updates.clone(), String::new()));
    if updates.is_empty() {
        return;
    }
    let inputs = app.data.inputs.clone();
    app.background(
        move || Ok((preview::guess(&installed, &inputs, &updates)?, updates)),
        |app, result| {
            let Ok((preview, updates)) = result else { return };
            let count = preview.changes.list.len();
            let text = if count == 0 {
                "Which packages change is known after the build".into()
            } else {
                format!("About {} change", words::count(count, "package"))
            };
            app.updates.brings = Some((updates, text));
        },
    );
}

pub fn draw(app: &mut App, frame: &mut Frame, area: Rect) {
    guess(app);
    let [left, right] = look::sides(area, LIST, NARROW, app.shows_details);
    if let Some(left) = left {
        draw_list(app, frame, left);
    }
    if let Some(right) = right {
        draw_details(app, frame, right);
    }
}

fn draw_list(app: &mut App, frame: &mut Frame, area: Rect) {
    let aside = match app.data.check.time {
        _ if app.updates.is_checking => format!("{} asking", look::turning(app.beat)),
        0 => "not checked yet".into(),
        time => format!("checked {}", words::ago(time)),
    };
    let title = if app.data.is_loaded { app.data.about_sources() } else { "Updates".into() };
    let inside = look::pane(frame, area, &title, &aside);
    let mut rows = Vec::new();
    if let Some(remote) = app.data.remote.as_ref().filter(|remote| !remote.waiting.is_empty()) {
        let text = format!("{} for your configuration", words::count(remote.waiting.len(), "new commit"));
        rows.push(Row::new(OWN, Line::styled(text, NEWS), Span::styled("p gets them", DIM)));
        rows.push(Row::gap());
    }
    let mut inputs: Vec<_> = app.data.watched().map(|input| (input, app.data.state(input))).collect();
    let order = |state: &Found| match state {
        Found::New(_) => 0,
        Found::Failed(_) => 1,
        Found::Unknown => 2,
        Found::Current => 3,
        Found::Fixed => 4,
    };
    inputs.sort_by_key(|(input, state)| (order(state), input.name.clone()));
    let width = inputs.iter().map(|(input, _)| look::wide(&input.name)).max().unwrap_or(0).min(24);
    for (input, state) in inputs {
        let old = words::short(&input.revision);
        let (mark, way, aside) = match &state {
            Found::New(new) => {
                let is_in = !app.updates.left_out.contains(&input.name);
                let mark = if is_in { Span::styled("● ", GOOD) } else { Span::styled("○ ", DIM) };
                let aside = Span::styled(words::age(input.modified), DIM);
                (mark, Span::raw(format!("{old} → {}", words::short(new))), aside)
            }
            Found::Failed(_) => {
                (Span::styled("! ", BAD), Span::styled(old.to_string(), DIM), Span::styled("no answer", BAD))
            }
            Found::Unknown => {
                (Span::raw("  "), Span::styled(old.to_string(), DIM), Span::styled("not checked", DIM))
            }
            Found::Current => {
                (Span::raw("  "), Span::styled(old.to_string(), DIM), Span::styled("up to date", DIM))
            }
            Found::Fixed => (Span::raw("  "), Span::styled(old.to_string(), DIM), Span::styled("fixed", DIM)),
        };
        let name = Span::raw(look::fit(&input.name, width + 2));
        rows.push(Row::new(&input.name, Line::from(vec![mark, name, way]), aside));
    }
    if rows.is_empty() {
        app.updates.list.set(&[]);
        let text = match &app.data.lock_problem {
            Some(problem) => problem.text(),
            None if app.data.is_loaded => "Your configuration has no sources that can be updated.".into(),
            None => String::new(),
        };
        let lines = look::wrap(&text, inside.width.into());
        look::text(frame, inside, lines.into_iter().map(|line| Line::styled(line, DIM)).collect(), 0);
        return;
    }
    app.updates.list.draw(frame, inside, &rows);
}

fn draw_details(app: &mut App, frame: &mut Frame, area: Rect) {
    let inside = look::pane(frame, area, "What is new", "");
    let width = usize::from(inside.width);
    let mut lines = Vec::new();
    let updates = chosen(app);
    let brings = app.updates.brings.as_ref().filter(|(known, _)| *known == updates);
    if let Some((_, text)) = brings.filter(|(updates, text)| !updates.is_empty() && !text.is_empty()) {
        lines.extend(look::wrap(text, width).into_iter().map(|line| Line::styled(line, STRONG)));
        lines.push(Line::default());
    }
    let name = app.updates.list.chosen.clone().unwrap_or_default();
    if name == OWN {
        lines.extend(own(app.data.remote.as_ref(), width));
    } else if let Some(input) = app.data.inputs.iter().find(|input| input.name == name).cloned() {
        lines.push(Line::styled(input.name.clone(), STRONG));
        match app.data.state(&input) {
            Found::New(new) => {
                let key = (input.name.clone(), new.clone());
                match app.updates.ways.get(&key) {
                    None => {
                        app.updates.ways.insert(key.clone(), None);
                        app.background(
                            move || Way::find(&input.origin, &input.revision, &new),
                            move |app, way| {
                                let way = way.map_err(|error| Problem::of(&error));
                                app.updates.ways.insert(key, Some(way));
                            },
                        );
                    }
                    Some(None) => lines.push(Line::styled("Asking what is new", DIM)),
                    Some(Some(Err(problem))) => {
                        let text = format!("{problem}. {}", problem.text());
                        lines
                            .extend(look::wrap(&text, width).into_iter().map(|line| Line::styled(line, DIM)));
                    }
                    Some(Some(Ok(way))) => {
                        lines.push(Line::styled(words::count(way.count, "commit"), DIM));
                        lines.push(Line::default());
                        lines
                            .extend(way.newest.iter().take(COMMITS).map(|commit| commit_line(commit, width)));
                    }
                }
            }
            Found::Failed(said) => {
                let problem = check::reason(&input.name, &said);
                let text = format!("{problem}. {}", problem.text());
                lines.extend(look::wrap(&text, width).into_iter().map(Line::raw));
            }
            Found::Fixed => {
                lines.push(Line::styled("Its address names one version, so it never changes.", DIM))
            }
            Found::Current => {
                lines.push(Line::styled(format!("Up to date, {}", words::age(input.modified)), DIM))
            }
            Found::Unknown => lines.push(Line::styled("Nobody has asked it yet. r does that.", DIM)),
        }
    }
    look::text(frame, inside, lines, 0);
}

fn commit_line(commit: &Commit, width: usize) -> Line<'static> {
    let age = words::since(commit.time);
    let title = look::fit(&commit.title, width.saturating_sub(look::wide(&age) + 2));
    Line::from(vec![Span::raw(title), Span::styled(format!("  {age}"), DIM)])
}

/// The commits of others that are not here yet.
fn own(remote: Option<&Remote>, width: usize) -> Vec<Line<'static>> {
    let Some(remote) = remote else { return Vec::new() };
    let mut lines = vec![Line::styled("Your configuration", STRONG)];
    if remote.is_split() {
        let text = format!(
            "{} here are not on the server, and the server has others. Bring both together with Git first.",
            words::count(remote.ahead, "commit"),
        );
        lines.extend(look::wrap(&text, width).into_iter().map(|line| Line::styled(line, BAD)));
    }
    lines.push(Line::default());
    lines.extend(remote.waiting.iter().map(|commit| commit_line(commit, width)));
    lines
}

pub fn hints(app: &App) -> Vec<(&'static str, &'static str)> {
    let mut hints = Vec::new();
    if !chosen(app).is_empty() {
        hints.push(("Enter", "update"));
    }
    if !app.data.news().is_empty() {
        hints.extend([("Space", "take or leave"), ("a", "all")]);
    }
    if app.data.remote.as_ref().is_some_and(|remote| !remote.waiting.is_empty()) {
        hints.push(("p", "get the commits"));
    }
    hints.push(("r", "check"));
    hints
}

pub fn key(app: &mut App, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Char(' ') => {
            let name = app.updates.list.chosen.clone().unwrap_or_default();
            if app.data.news().iter().any(|(other, _)| *other == name) && !app.updates.left_out.remove(&name)
            {
                app.updates.left_out.insert(name);
            }
        }
        KeyCode::Char('a') => {
            if app.updates.left_out.is_empty() {
                app.updates.left_out = app.data.news().into_iter().map(|(name, _)| name).collect();
            } else {
                app.updates.left_out.clear();
            }
        }
        KeyCode::Char('r') => check(app),
        KeyCode::Char('p') => app.order(Task::Pull),
        KeyCode::Enter if app.updates.list.chosen.as_deref() == Some(OWN) => app.order(Task::Pull),
        KeyCode::Enter => {
            let updates = chosen(app);
            if updates.is_empty() {
                app.tell("There is nothing new to take", false);
            } else {
                // Whatever is changed and not built comes with it.
                let task = jobs::preparing(updates, &app.data, app.draft.now());
                app.order(task);
            }
        }
        _ => return app.updates.list.key(key),
    }
    true
}
