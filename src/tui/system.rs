//! The switches of the configuration, by the categories of the files that they stand in.

use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent},
    layout::Rect,
    text::{Line, Span},
};

use super::{
    app::App,
    list::{List, Row},
    look::{self, DIM, GOOD, NEWS, STRONG},
    menu::{Answer, Menu},
    start,
};
use crate::{
    engine::switches::{Value, Values},
    view::{
        system::{Item, Kind, Known},
        words,
    },
};

const LIST: u16 = 58;
pub const NARROW: u16 = 84;
/// How much of the values is seen in the list.
const VALUE: usize = 26;

#[derive(Default)]
pub struct State {
    list: List,
    from: usize,
}

/// Everything as it would be after the next build.
fn chosen(app: &App) -> Values {
    let mut values = app.data.switches.values();
    values.extend(app.draft.now().switches.clone());
    values
}

/// Does something with what is known. The words for it live as long as that.
fn with<T>(app: &App, then: impl FnOnce(&Known) -> T) -> T {
    then(&Known { switches: &app.data.switches, values: &chosen(app) })
}

/// The row that somebody is at.
fn item(app: &App) -> Option<Item> {
    fn find(items: Vec<Item>, key: &str) -> Option<Item> {
        items.into_iter().find_map(|item| if item.key == key { Some(item) } else { find(item.parts, key) })
    }
    let key = app.system.list.chosen.as_deref()?;
    with(app, |known| known.groups(false)).into_iter().find_map(|group| find(group.items, key))
}

pub fn draw(app: &mut App, frame: &mut Frame, area: Rect) {
    if app.data.switches.list.is_empty() {
        return draw_list(app, frame, area);
    }
    let [left, right] = look::sides(area, LIST, NARROW, app.shows_details);
    if let Some(left) = left {
        draw_list(app, frame, left);
    }
    if let Some(right) = right {
        draw_details(app, frame, right);
    }
}

fn draw_list(app: &mut App, frame: &mut Frame, area: Rect) {
    let (on, all) = with(app, |known| known.count());
    let aside = if all > 0 { format!("{on} of {all} are on") } else { String::new() };
    let inside = look::pane(frame, area, "System", &aside);
    let mut rows = Vec::new();
    with(app, |known| {
        for group in known.groups(false) {
            if !rows.is_empty() {
                rows.push(Row::gap());
            }
            rows.push(Row::title(&group.name, 0));
            for item in &group.items {
                add(known, item, 0, true, &mut rows);
            }
        }
    });
    if rows.is_empty() {
        look::quiet(frame, inside, &nothing(app));
    }
    app.system.list.draw(frame, inside, &rows);
}

/// Adds the row of a switch and those of its parts, which only matter while the whole is on.
fn add(known: &Known, item: &Item, depth: usize, matters: bool, rows: &mut Vec<Row>) {
    let is_on = known.is_on(&item.key);
    let value = match item.kind {
        Kind::Switch => if is_on { "on" } else { "off" }.to_string(),
        _ => value(known, &item.key),
    };
    let (sign, color) = match item.kind {
        Kind::Switch if is_on && matters => ("● ", GOOD),
        Kind::Switch if is_on => ("● ", DIM),
        Kind::Switch => ("○ ", DIM),
        _ => ("  ", DIM),
    };
    let is_strong = matters && (is_on || item.kind != Kind::Switch);
    let line = vec![
        Span::raw("  ".repeat(depth)),
        Span::styled(sign, color),
        Span::styled(item.name.clone(), if is_strong { look::NORMAL } else { DIM }),
    ];
    let style = if known.is_waiting(&item.key) { NEWS } else { DIM };
    rows.push(Row::new(&item.key, Line::from(line), Span::styled(look::cut(&value, VALUE), style)));
    for part in &item.parts {
        add(known, part, depth + 1, matters && is_on, rows);
    }
}

fn value(known: &Known, key: &str) -> String {
    match known.values.get(key) {
        Some(Value::List(list)) if list.is_empty() => "none".into(),
        Some(Value::List(list)) => list.join(" + "),
        Some(value) => value.text(),
        None => String::new(),
    }
}

/// Why there is nothing to switch, and what to do about it.
fn nothing(app: &App) -> Vec<String> {
    let switches = &app.data.switches;
    if !app.data.is_loaded || app.data.place.is_none() {
        return Vec::new();
    }
    if let Some(proposal) = &switches.start {
        let mut lines = vec![
            "One file, then its settings are switches here: whatever it sets to true or false, to a text or to a \
             list of texts. If you have one already, write only the first line at its top:"
                .into(),
            String::new(),
            proposal.text.lines().next().unwrap_or_default().into(),
            String::new(),
        ];
        lines.extend(start::lines(proposal));
        return lines;
    }
    let problem = switches.files.iter().find_map(|file| file.problem.as_ref());
    match problem {
        Some(problem) => vec![format!("{problem}."), problem.text()],
        None => {
            vec!["Only what is set to true or false, to a text or to a list of texts can be switched.".into()]
        }
    }
}

fn draw_details(app: &mut App, frame: &mut Frame, area: Rect) {
    let inside = look::pane(frame, area, "Details", "");
    let Some(item) = item(app) else { return };
    let width = usize::from(inside.width);
    let mut lines = vec![Line::styled(item.name.clone(), STRONG)];
    if item.text != item.key {
        lines.extend(look::wrap(&item.text, width).into_iter().map(Line::raw));
    }
    lines.push(Line::default());
    with(app, |known| {
        if known.is_waiting(&item.key) {
            lines.push(Line::styled("Comes with the next build", NEWS));
            lines.push(Line::default());
        }
        let list = known.list(&item.key);
        let is_chosen = |name: &str| list.iter().any(|one| one == name) || known.text(&item.key) == name;
        let options = if item.kind == Kind::Switch { Vec::new() } else { known.options(&item.key) };
        for option in &options {
            let is_chosen = is_chosen(option);
            let sign = if is_chosen { Span::styled("● ", GOOD) } else { Span::styled("○ ", DIM) };
            let name = Span::styled(look::cut(option, width - 2), if is_chosen { STRONG } else { DIM });
            lines.push(Line::from(vec![sign, name]));
        }
        if !options.is_empty() {
            lines.push(Line::default());
        }
        let file = known.switches.get(&item.key).map(|one| one.file.clone()).unwrap_or_default();
        for text in [&item.key, &file] {
            lines.extend(look::wrap(text, width).into_iter().map(|line| Line::styled(line, DIM)));
        }
        if item.kind == Kind::Fixed {
            lines.push(Line::default());
            let text = "What else can stand here is not known, so it is changed by hand.";
            lines.extend(look::wrap(text, width).into_iter().map(|line| Line::styled(line, DIM)));
        }
    });
    app.system.from = app.system.from.min(look::text(frame, inside, lines, app.system.from));
}

pub fn hints(app: &App) -> Vec<(&'static str, &'static str)> {
    match item(app).map(|item| (item.kind, item.key)) {
        Some((Kind::Switch, key)) => {
            vec![("Space", if with(app, |known| known.is_on(&key)) { "off" } else { "on" })]
        }
        Some((Kind::One | Kind::Several, _)) => vec![("Enter", "choose")],
        None if app.data.switches.start.as_ref().is_some_and(|start| !start.is_made) => {
            vec![("Enter", "make the file")]
        }
        None if app.data.is_loaded => vec![("Enter", "read it again")],
        _ => Vec::new(),
    }
}

pub fn key(app: &mut App, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Char(' ') | KeyCode::Enter => match item(app) {
            Some(item) => turn(app, &item),
            None if key.code == KeyCode::Enter => match app.data.switches.start.clone() {
                Some(proposal) => start::make(app, proposal),
                None => app.load(false),
            },
            None => {}
        },
        KeyCode::Char('J') => app.system.from += 5,
        KeyCode::Char('K') => app.system.from = app.system.from.saturating_sub(5),
        _ => {
            let is_taken = app.system.list.key(key);
            if is_taken {
                app.system.from = 0;
            }
            return is_taken;
        }
    }
    true
}

fn turn(app: &mut App, item: &Item) {
    match item.kind {
        Kind::Switch => {
            let is_on = with(app, |known| known.is_on(&item.key));
            choose(app, &item.key, Value::Switch(!is_on));
        }
        Kind::One | Kind::Several => ask(app, item.clone(), None),
        Kind::Fixed | Kind::Preview => app.tell("Nobody knows what else can stand here", false),
    }
}

/// Shows what there is to choose from. Where several can be chosen, it comes back until somebody closes it.
fn ask(app: &mut App, item: Item, at: Option<&str>) {
    let (answers, now) = with(app, |known| {
        let list = known.list(&item.key);
        let options = known.options(&item.key).into_iter();
        let answers = options.map(|name| {
            let is_in = list.contains(&name);
            let sign = if item.kind == Kind::One {
                ""
            } else if is_in {
                "● "
            } else {
                "○ "
            };
            Answer::new(&name, format!("{sign}{name}"), "")
        });
        (answers.collect(), known.text(&item.key).to_string())
    });
    let title = item.name.clone();
    let menu = Menu::choose(title, answers, move |app, name| {
        if item.kind == Kind::One {
            return choose(app, &item.key, Value::Text(name.into()));
        }
        match with(app, |known| known.turned(&item.key, name)) {
            Some(list) => choose(app, &item.key, Value::List(list)),
            None => app.tell("One has to stay, because something else is chosen from it", false),
        }
        ask(app, item, Some(name));
    });
    app.menu = Some(menu.at(at.unwrap_or(&now)));
}

/// Takes another value into the draft, and whatever has to change with it.
fn choose(app: &mut App, key: &str, value: Value) {
    let (values, note) = with(app, |known| known.choose(key, value));
    app.want(|wanted| wanted.switches = values);
    if !note.is_empty() {
        app.tell(words::sentence(&note), false);
    }
}
