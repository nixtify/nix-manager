//! The programs of the lists and those of this user, and everything in Nixpkgs for somebody who searches.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent},
    layout::Rect,
    style::Style,
    text::{Line, Span},
};

use super::{
    app::App,
    list::{List, Row},
    look::{self, BAD, DIM, GOOD, NEWS, STRONG},
    menu::{self, Answer, Menu},
};
use crate::{
    engine::{
        details::Details,
        draft::Wish,
        explain::Problem,
        generations::RUNNING,
        history::Task,
        index::{Found, Index},
        listfile::plain_name,
        lists::{self, Home},
        preview,
        profiles::Entry,
        store::{self, split_name},
        weight::Weight,
    },
    util::Cancel,
    view::{
        about,
        programs::{self, Group, Item, Key, Offer, Sign, Sources, Switch},
        subject::{self, Act, Known, Next, Standing, Subject},
        words,
    },
};

/// The part of the page for the list.
const LIST: u16 = 46;
/// Below this there is only room for one of both.
pub const NARROW: u16 = 72;
/// How many results of a search are shown.
const MOST: usize = 200;
/// Somebody who goes through the list does not want to know this about every program.
const PAUSE: Duration = Duration::from_millis(500);

#[derive(Default)]
pub struct State {
    pub list: List,
    sought: String,
    is_typing: bool,
    index: Option<Arc<Index>>,
    /// The list of packages is on its way.
    pub is_fetching: bool,
    /// Why there is no list of packages.
    problem: Option<Problem>,
    /// What the index says about the programs that somebody has, by their name in a list.
    known: HashMap<String, Found>,
    found: Option<Vec<Found>>,
    /// Grows with every search, so that a slow answer never replaces a newer one.
    turn: usize,
    next: Next,
    facts: Facts,
    /// How far the details are scrolled.
    from: usize,
}

/// What is found out about the chosen program.
#[derive(Default)]
struct Facts {
    key: Option<Key>,
    since: Option<Instant>,
    details: Option<Details>,
    weight: Option<Weight>,
    /// What it takes or brings, in words.
    size: String,
    why: String,
    cancel: Cancel,
}

impl State {
    pub fn is_typing(&self) -> bool {
        self.is_typing
    }

    /// Whether somebody could stay at a program, which nobody knows before.
    pub fn is_waiting(&self) -> bool {
        self.facts.since.is_some()
    }

    fn about(&self, name: &str) -> Option<Found> {
        let is_it = |found: &&Found| plain_name(found.entry().attribute).as_deref() == Some(name);
        self.known.get(name).or_else(|| self.found.as_ref()?.iter().find(is_it)).cloned()
    }
}

fn channel(app: &App) -> String {
    app.data.channel(app.settings.programs.address().as_deref())
}

/// Looks up everything that somebody has.
pub fn refresh(app: &mut App) {
    let lists = app.data.home.lists();
    let listed = lists
        .into_iter()
        .flat_map(|lists| lists.programs.iter().map(|program| &program.name).chain(&lists.leaving).cloned());
    let mine = app.data.programs.iter().filter_map(|entry: &Entry| plain_name(entry.short()));
    let names: HashSet<String> = listed.chain(mine).chain(app.draft.now().programs.keys().cloned()).collect();
    let channel = channel(app);
    // The system can be another one now.
    app.background(
        move || {
            let index = Index::recall(&channel);
            let known = index.as_ref().map(|index| index.pick(&names)).unwrap_or_default();
            Ok((index, known, preview::installed()?))
        },
        |app, result| match result {
            Ok((index, known, installed)) => {
                let is_missing = index.is_none();
                app.installed = Some(Arc::new(installed));
                app.programs.index = index;
                app.programs.known.extend(known);
                app.programs.facts = Facts::default();
                if is_missing {
                    fetch(app);
                } else if app.programs.found.is_some() {
                    search(app);
                }
            }
            Err(error) => app.tell(format!("Cannot look into your system: {error}"), true),
        },
    );
}

/// Gets the list of all packages for the first time.
fn fetch(app: &mut App) {
    if app.programs.is_fetching || app.programs.problem.is_some() {
        return;
    }
    app.programs.is_fetching = true;
    let channel = channel(app);
    app.background(
        move || Index::update(&channel),
        |app, result| {
            app.programs.is_fetching = false;
            match result {
                Ok(_) => refresh(app),
                Err(error) => app.programs.problem = Some(Problem::of(&error)),
            }
        },
    );
}

fn search(app: &mut App) {
    let state = &mut app.programs;
    state.turn += 1;
    let (turn, sought) = (state.turn, state.sought.trim().to_string());
    if sought.is_empty() {
        state.found = None;
        return;
    }
    let Some(index) = state.index.clone() else {
        state.problem = None;
        return fetch(app);
    };
    app.background(
        move || Ok(index.find(&sought)),
        move |app, result| {
            if app.programs.turn == turn {
                app.programs.found = result.ok();
            }
        },
    );
}

fn items(app: &App) -> Vec<Item> {
    let state = &app.programs;
    let sources = Sources {
        lists: app.data.home.lists(),
        wanted: app.draft.now(),
        mine: &app.data.programs,
        news: &app.data.program_news,
        known: &state.known,
        installed: app.installed.as_deref(),
        pictures: None,
    };
    let words = state.sought.trim().to_lowercase();
    match &state.found {
        Some(found) if !words.is_empty() => {
            // Something that somebody has can come from elsewhere, where the search does not look.
            let mut items = sources.found(found, MOST);
            let own = sources.chosen().into_iter().filter(|item| item.name.to_lowercase().contains(&words));
            let own = own.filter(|item| !items.iter().any(|other| other.key == item.key));
            let own: Vec<Item> = own.map(|item| Item { group: Group::Here, ..item }).collect();
            items.splice(0..0, own);
            items
        }
        _ if !words.is_empty() => Vec::new(),
        _ => sources.chosen(),
    }
}

fn chosen(app: &App) -> Option<Key> {
    let text = app.programs.list.chosen.as_deref()?;
    let package = text.strip_prefix("package ").map(|name| Key::Package(name.into()));
    package.or_else(|| Some(Key::Mine(text.strip_prefix("mine ")?.into())))
}

fn subject(app: &App, key: &Key) -> Subject {
    let known = Known {
        data: &app.data,
        wanted: app.draft.now(),
        installed: app.installed.as_deref(),
        has_index: app.programs.index.is_some(),
    };
    Subject::new(&known, key, |name| app.programs.about(name))
}

/// Finds out more about a program once somebody stays at it.
pub fn wait(app: &mut App) {
    let key = chosen(app);
    if app.programs.facts.key != key {
        app.programs.facts.cancel.cancel();
        let subject = key.as_ref().map(|key| subject(app, key));
        let found = subject.as_ref().and_then(|subject| subject.found.as_ref());
        let details = found.and_then(|found| Details::read(&channel(app), found.entry().attribute));
        let since = subject.is_some().then(Instant::now);
        app.programs.facts = Facts { key, since, details, ..Facts::default() };
        app.programs.from = 0;
        return;
    }
    if app.programs.facts.since.is_some_and(|since| since.elapsed() >= PAUSE) {
        app.programs.facts.since = None;
        if let Some(key) = key.filter(|_| !app.job.is_running()) {
            measure(app, key);
        }
    }
}

/// Asks how much room something takes, or what comes with it.
fn measure(app: &mut App, key: Key) {
    let subject = subject(app, &key);
    let entry = subject.found.as_ref().map(Found::entry);
    let here = match (&subject.standing, &entry) {
        (Standing::Mine { entry, .. }, _) => {
            entry.paths.first().map(|path| (path.clone(), split_name(path).0.to_string()))
        }
        (_, Some(entry)) if subject.is_here() => Some((RUNNING.to_string(), entry.name.to_string())),
        _ => None,
    };
    if let Some((root, name)) = here {
        let is_brought = subject.standing == Standing::Free;
        app.background(
            move || store::reason(&root, &name),
            move |app, reason| {
                let Ok(Some(reason)) = reason else { return };
                if app.programs.facts.key.as_ref() == Some(&key) {
                    app.programs.facts.size = about::takes(&reason);
                    app.programs.facts.why = if is_brought { about::why(&reason) } else { String::new() };
                }
            },
        );
    } else if let (Some(entry), Some(place)) = (entry, app.data.place.clone()) {
        if entry.is_blocked {
            return;
        }
        app.programs.facts.size = "calculating".into();
        let (attribute, is_free) = (entry.attribute.to_string(), entry.is_free);
        let cancel = app.programs.facts.cancel.clone();
        app.background(
            move || Weight::ask(&place, &attribute, is_free, &cancel),
            move |app, weight| {
                if app.programs.facts.key.as_ref() == Some(&key) {
                    app.programs.facts.size =
                        weight.as_ref().map_or_else(|_| "not known".into(), about::brings);
                    app.programs.facts.weight = weight.ok();
                }
            },
        );
    }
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
    let items = items(app);
    let count = items.len();
    let aside = match app.programs.index.as_ref().map(|index| index.count()) {
        _ if app.programs.is_fetching => format!("{} getting the list", look::turning(app.beat)),
        Some(all) if app.programs.sought.is_empty() => format!("{} in Nixpkgs", words::thousands(all)),
        _ if count >= MOST => format!("the first {MOST}"),
        _ => String::new(),
    };
    let mut inside = look::pane(frame, area, "Programs", &aside);
    if app.programs.is_typing || !app.programs.sought.is_empty() {
        if app.programs.is_typing {
            menu::field(frame, Rect { height: 1, ..inside }, &app.programs.sought);
        } else {
            let line = vec![Span::styled("> ", DIM), Span::styled(app.programs.sought.clone(), DIM)];
            frame.render_widget(Line::from(line), Rect { height: 1, ..inside });
        }
        inside = Rect { y: inside.y + 1, height: inside.height.saturating_sub(1), ..inside };
    }
    if count == 0 {
        app.programs.list.set(&[]);
        let lines = nothing(app).into_iter().flat_map(|text| look::wrap(&text, inside.width.into()));
        look::text(frame, inside, lines.map(|line| Line::styled(line, DIM)).collect(), 0);
        return;
    }
    let mut rows = Vec::new();
    for row in programs::rows(items) {
        match row {
            programs::Row::Title { name, count, .. } => {
                if !rows.is_empty() {
                    rows.push(Row::gap());
                }
                rows.push(Row::title(&name, count));
            }
            programs::Row::Program(item) => rows.push(program(&item, inside.width.into())),
        }
    }
    app.programs.list.draw(frame, inside, &rows);
}

/// Why the list is empty, and what to do about it.
fn nothing(app: &App) -> Vec<String> {
    if !app.data.is_loaded {
        return Vec::new();
    }
    if !app.programs.sought.trim().is_empty() {
        return match &app.programs.problem {
            _ if app.programs.is_fetching => {
                vec!["Getting the list of all packages. That takes a moment.".into()]
            }
            Some(problem) => vec![format!("{problem}. {}", problem.text())],
            None if app.programs.found.is_none() => vec!["Searching".into()],
            None => vec!["Nothing has that name.".into()],
        };
    }
    match &app.data.home {
        Home::Lists(_) => vec!["Your list is empty. Press / to search for a program.".into()],
        Home::NoList(proposal) if app.data.place.is_some() => vec![
            "There is no list of programs yet.".into(),
            String::new(),
            if proposal.is_made {
                format!(
                    "{} is there, but nothing leads to it. Add this line to the file next to it:",
                    proposal.name
                )
            } else {
                format!(
                    "Enter makes an empty one: {}. After that, this line leads to it, in the file next to it:",
                    proposal.name
                )
            },
            String::new(),
            proposal.line.clone(),
        ],
        Home::NoList(_) => Vec::new(),
    }
}

fn program(item: &Item, width: usize) -> Row {
    let (sign, style) = match (&item.sign, item.switch) {
        (Sign::Leaves, _) => ("−", BAD),
        (Sign::NotBuilt, Switch::On) => ("+", NEWS),
        (Sign::NotBuilt, _) => ("○", NEWS),
        (Sign::Broken, _) => ("●", BAD),
        (_, Switch::On) => ("●", GOOD),
        (_, Switch::Off) => ("○", DIM),
        _ if item.group == Group::Nixpkgs => (" ", DIM),
        _ => ("●", GOOD),
    };
    let news = if let Sign::News(next) = &item.sign { Some(next.clone().unwrap_or_default()) } else { None };
    let says = match &news {
        Some(next) if next.is_empty() => "update".into(),
        Some(next) => format!("→ {next}"),
        None => item.says().0.to_string(),
    };
    let is_quiet = item.switch == Switch::Off || item.sign == Sign::Leaves;
    let room = width.saturating_sub(look::wide(&says) + 4);
    let name = look::cut(&item.name, room);
    let version = look::cut(&item.version, room.saturating_sub(look::wide(&name) + 2));
    let line = vec![
        Span::styled(format!("{sign} "), style),
        Span::styled(name, if is_quiet { DIM } else { Style::new() }),
        Span::styled(format!("  {version}"), DIM),
    ];
    let aside = if news.is_some() {
        NEWS
    } else if item.sign == Sign::Broken {
        BAD
    } else {
        DIM
    };
    Row::new(&item.id, Line::from(line), Span::styled(says, aside))
}

fn draw_details(app: &mut App, frame: &mut Frame, area: Rect) {
    let inside = look::pane(frame, area, "Details", "");
    let Some(key) = chosen(app) else { return };
    let lines = details(app, &subject(app, &key), inside.width.into());
    app.programs.from = app.programs.from.min(look::text(frame, inside, lines, app.programs.from));
}

/// Everything about the chosen program.
fn details(app: &App, subject: &Subject, width: usize) -> Vec<Line<'static>> {
    let facts = &app.programs.facts;
    let known = facts.details.as_ref();
    let entry = subject.found.as_ref().map(Found::entry);
    let title = vec![
        Span::styled(subject.name.clone(), STRONG),
        Span::styled(format!("  {}", subject.version(facts.weight.as_ref())), DIM),
    ];
    let mut lines = vec![Line::from(title)];
    let says = |text: &str, style: Style| -> Vec<Line<'static>> {
        look::wrap(text, width).into_iter().map(|line| Line::styled(line, style)).collect()
    };
    if let Some(entry) = &entry {
        lines.extend(says(entry.description, look::NORMAL));
    } else if subject.is_unknown {
        lines.extend(says("The list of packages has nothing with this name.", DIM));
    }
    let state = words::sentence(&subject.state());
    if !state.is_empty() {
        lines.push(Line::default());
        lines.extend(says(&state, STRONG));
    }
    for warning in subject.warnings(known) {
        lines.push(Line::default());
        lines.extend(menu::remark(&warning.text, width, warning.is_bad));
        lines.extend(says(warning.advice, look::NORMAL));
        lines.extend(says(warning.line.as_deref().unwrap_or_default(), STRONG));
    }
    lines.push(Line::default());
    let mut fact = |name: &str, text: &str| {
        if !text.is_empty() {
            let texts = look::wrap(text, width.saturating_sub(10));
            lines.extend(texts.into_iter().enumerate().map(|(at, text)| {
                let name = look::fit(if at == 0 { name } else { "" }, 10);
                Line::from(vec![Span::styled(name, DIM), Span::raw(text)])
            }));
        }
    };
    if let Some(line) = place(app, subject)
        && let Some(lists) = app.data.home.lists()
    {
        fact("category", &about::place(&line, &about::computers(&lists.files)));
    }
    fact("size", &facts.size);
    fact("here for", &facts.why);
    if let Some(details) = known {
        let is_free = entry.as_ref().is_none_or(|entry| entry.is_free);
        fact("licence", &about::licence(details, is_free));
        fact("command", &details.program);
    }
    if let Standing::Mine { entry, .. } = &subject.standing {
        fact("source", &entry.source);
    }
    fact("page", entry.as_ref().map(|entry| entry.page).unwrap_or_default());
    if let Some(details) = known {
        lines.push(Line::default());
        lines.extend(says(&about::prose(details), DIM));
    }
    lines
}

/// Where its line stands, or where it would.
fn place(app: &App, subject: &Subject) -> Option<lists::Line> {
    match &subject.standing {
        Standing::Listed { line, .. } | Standing::Leaving(line) => Some(line.clone()),
        Standing::Free if !subject.is_blocked() => Some(proposal(app, &subject.name)),
        _ => None,
    }
}

fn proposal(app: &App, name: &str) -> lists::Line {
    subject::proposal(app.data.home.lists(), app.draft.now(), &app.programs.next, name)
}

pub fn hints(app: &App) -> Vec<(&'static str, &'static str)> {
    if app.programs.is_typing {
        return vec![("↓", "to the results"), ("Esc", "close the search")];
    }
    let mut hints = vec![("/", "search")];
    let item = chosen(app).map(|key| subject(app, &key));
    let offer = item.map(|subject| subject.standing);
    let space = match &offer {
        Some(Standing::Listed { line, .. }) if line.is_on => "off",
        Some(Standing::Listed { .. }) => "on",
        Some(Standing::Leaving(_)) => "keep",
        Some(Standing::Free) => "install",
        Some(Standing::Mine { news: Some(_), .. }) => "update",
        _ => "",
    };
    if !space.is_empty() {
        hints.push(("Space", space));
    }
    if offer.is_some() {
        hints.push(("Enter", "more"));
    }
    if matches!(offer, Some(Standing::Listed { .. })) {
        hints.extend([("d", "remove"), ("c", "category")]);
    }
    if !app.programs.sought.is_empty() {
        hints.push(("Esc", "back to the list"));
    }
    hints
}

pub fn key(app: &mut App, key: KeyEvent) -> bool {
    if app.programs.is_typing {
        return typing(app, key);
    }
    match key.code {
        KeyCode::Char('/') => app.programs.is_typing = true,
        KeyCode::Esc if !app.programs.sought.is_empty() => forget(app),
        KeyCode::Char('J') => app.programs.from += 5,
        KeyCode::Char('K') => app.programs.from = app.programs.from.saturating_sub(5),
        KeyCode::Char(' ') => offer(app),
        KeyCode::Enter if chosen(app).is_none() => make_list(app),
        KeyCode::Enter => more(app),
        KeyCode::Char('d') => {
            let subject = chosen(app).map(|key| subject(app, &key));
            match subject.as_ref().map(|subject| &subject.standing) {
                Some(Standing::Listed { .. }) => act(app, Act::Remove),
                Some(Standing::Mine { .. }) => act(app, Act::Uninstall),
                _ => {}
            }
        }
        KeyCode::Char('c') => ask_category(app),
        KeyCode::Char('f') => ask_form(app),
        KeyCode::Char('l') => ask_list(app),
        _ => return app.programs.list.key(key),
    }
    true
}

fn typing(app: &mut App, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Esc => forget(app),
        KeyCode::Enter | KeyCode::Down | KeyCode::Tab => app.programs.is_typing = false,
        _ => {
            if menu::edit(&mut app.programs.sought, key) {
                app.programs.list.restart();
                search(app);
            }
        }
    }
    true
}

/// Ends the search. The program that was chosen in it stays so, if it is in the list.
fn forget(app: &mut App) {
    app.programs.is_typing = false;
    app.programs.sought.clear();
    search(app);
}

/// What Space does: the most likely thing.
fn offer(app: &mut App) {
    let Some(key) = chosen(app) else { return };
    let item = items(app).into_iter().find(|item| item.key == key);
    let act_of = |offer| match offer {
        Offer::Install => Act::Add,
        Offer::Update => Act::Update,
        Offer::On => Act::On,
        Offer::Off => Act::Off,
        Offer::Keep => Act::Keep,
    };
    let subject = subject(app, &key);
    let has_lists = app.data.home.lists().is_some();
    let wanted = item.and_then(|item| item.offer()).map(act_of);
    let acts = subject.acts(app.programs.facts.details.as_ref(), has_lists);
    let first = acts.iter().find(|act| wanted == Some(**act)).or_else(|| {
        let is_new = subject.standing == Standing::Free && !subject.is_here();
        acts.first().filter(|_| is_new)
    });
    match first.copied() {
        Some(Act::AddAnyway | Act::SetUp) | None => more(app),
        Some(first) => act(app, first),
    }
}

/// Everything that can be done with the chosen program.
fn more(app: &mut App) {
    let Some(key) = chosen(app) else { return };
    let subject = subject(app, &key);
    let lists = app.data.home.lists();
    let acts = subject.acts(app.programs.facts.details.as_ref(), lists.is_some());
    let is_working = app.job.is_running();
    let is_ready = |act: &Act| !(act.is_job() && is_working || act.needs_it() && subject.is_blocked());
    let acts: Vec<Act> = acts.into_iter().filter(is_ready).collect();
    let mut answers: Vec<Answer> = acts
        .iter()
        .enumerate()
        .map(|(at, act)| Answer::new(at.to_string(), act.words().0, act.words().1))
        .collect();
    if let Some((line, lists)) = place(app, &subject).zip(lists) {
        answers.push(Answer::new("category", "Category", &line.category));
        if about::forms(&lists.releases, subject.has_module(app.programs.facts.details.as_ref()), &line.form)
            .len()
            > 1
        {
            let hint = "Another release, or set up by NixOS";
            answers.push(Answer::new("form", "Where it comes from", hint));
        }
        if lists.files.len() > 1 {
            answers.push(Answer::new("list", "For which computers", &line.list));
        }
    }
    if answers.is_empty() {
        return app.tell("Nix does not build it right now, so there is nothing to do", false);
    }
    app.menu = Some(Menu::choose(subject.name, answers, move |app, name| match name {
        "category" => ask_category(app),
        "form" => ask_form(app),
        "list" => ask_list(app),
        number => {
            if let Some(chosen) = number.parse().ok().and_then(|at: usize| acts.get(at)) {
                act(app, *chosen);
            }
        }
    }));
}

fn act(app: &mut App, act: Act) {
    let Some(key) = chosen(app) else { return };
    let subject = subject(app, &key);
    let entry = subject.found.as_ref().map(Found::entry);
    let name = subject.name.clone();
    match (act, &subject.standing) {
        (Act::Add | Act::AddAnyway | Act::AddAsWell, _) => add(app),
        (Act::Allow, Standing::Listed { line, .. }) => {
            let wish = Wish { line: Some(line.clone()), allow: entry.map(|entry| entry.name.to_string()) };
            app.want(|wanted| wanted.wish(&name, wish));
        }
        (Act::Allow, _) => {}
        (Act::Keep, _) => app.want(|wanted| drop(wanted.programs.remove(&name))),
        (Act::On | Act::Off, _) => change(app, |line| line.is_on = act == Act::On, |_| {}),
        (Act::Remove, _) => app.want(|wanted| wanted.wish(&name, Wish { line: None, allow: None })),
        (Act::Update, _) => app.order(Task::UpdatePrograms { names: vec![name] }),
        (Act::Install | Act::Alone, _) => {
            let Some(entry) = entry else { return };
            let attribute = entry.attribute.to_string();
            let task = |allows_unfree| Task::AddProgram { attribute, allows_unfree };
            if entry.is_free {
                return app.order(task(false));
            }
            let task = task(true);
            let text = "It is not free software. Nix only installs it if you agree to that.";
            let title = format!("Install {name}?");
            app.menu = Some(Menu::confirm(title, text, "Install it", move |app| app.order(task)));
        }
        (Act::Uninstall, _) => {
            let title = format!("Remove {name}?");
            let text = "It goes at once. Its settings and your files stay.";
            let task = Task::RemoveProgram { name };
            app.menu = Some(Menu::confirm(title, text, "Remove it", move |app| app.order(task)));
        }
        (Act::SetUp, _) => {
            forget(app);
            app.programs.list.restart();
            if app.data.programs.is_empty() {
                app.tell("There is no list of programs yet", false);
            } else {
                make_list(app);
            }
        }
    }
}

/// Changes the line of the chosen program. Without one, it is remembered for the next line.
fn change(app: &mut App, change: impl FnOnce(&mut lists::Line), remember: impl FnOnce(&mut Next)) {
    let Some(key) = chosen(app) else { return };
    let subject = subject(app, &key);
    match subject.changed(change) {
        Some(wish) => app.want(|wanted| wanted.wish(&subject.name, wish)),
        None => remember(&mut app.programs.next),
    }
}

/// The place of the chosen program, if it has one that can be changed.
fn chosen_place(app: &App) -> Option<(Subject, lists::Line)> {
    let subject = subject(app, &chosen(app)?);
    let line = place(app, &subject).filter(|_| !matches!(subject.standing, Standing::Leaving(_)))?;
    app.data.home.lists().is_some().then_some((subject, line))
}

fn ask_category(app: &mut App) {
    if let Some((_, line)) = chosen_place(app) {
        choose_category(app, "Category", &line.category, |app, name| {
            change(app, |line| line.category = name.into(), |next| next.category = Some(name.into()));
        });
    }
}

/// Puts the chosen program into a list. Only somebody knows into which category.
fn add(app: &mut App) {
    let Some(subject) = chosen(app).map(|key| subject(app, &key)) else { return };
    let Some(found) = subject.found.clone() else { return };
    let attribute = found.entry().attribute.to_string();
    let name = plain_name(&attribute).unwrap_or(attribute);
    let category = proposal(app, &name).category;
    choose_category(app, format!("Category of {name}"), &category, move |app, category| {
        app.programs.next.category = Some(category.into());
        let wish = subject.added(proposal(app, &name));
        app.programs.known.insert(name.clone(), found);
        app.programs.list.chosen = Some(Key::Package(name.clone()).text());
        app.want(|wanted| wanted.wish(&name, wish));
    });
}

fn choose_category(
    app: &mut App,
    title: impl Into<String>,
    now: &str,
    then: impl FnOnce(&mut App, &str) + 'static,
) {
    let Some(lists) = app.data.home.lists() else { return };
    let mut names: Vec<_> = subject::categories(lists, app.draft.now()).into_iter().collect();
    names.sort_by_key(|(name, _)| name.to_lowercase());
    let answers =
        names.into_iter().map(|(name, count)| Answer::new(&name, &name, words::count(count, "program")));
    let answers = answers.chain([Answer::new("", "A new one", "")]).collect();
    let menu = Menu::choose(title, answers, move |app, name| {
        if name.is_empty() {
            app.menu = Some(Menu::type_in("A new category", then));
        } else {
            then(app, name);
        }
    });
    app.menu = Some(menu.at(now));
}

fn ask_form(app: &mut App) {
    let Some(((subject, line), lists)) = chosen_place(app).zip(app.data.home.lists()) else { return };
    let has_module = subject.has_module(app.programs.facts.details.as_ref());
    let forms = about::forms(&lists.releases, has_module, &line.form);
    if forms.len() < 2 {
        return app.tell("Your configuration has no other release of Nixpkgs", false);
    }
    let answers = forms.into_iter().map(|(name, text, hint)| Answer::new(name, text, hint)).collect();
    let menu = Menu::choose("Where it comes from", answers, move |app, name| {
        let (form, program) = (about::form(name), subject.name);
        let chosen = form.clone();
        change(app, |line| line.form = form, |next| next.form = Some((program, chosen)));
    });
    app.menu = Some(menu.at(about::form_name(&line.form)));
}

fn ask_list(app: &mut App) {
    let Some(((_, line), lists)) = chosen_place(app).zip(app.data.home.lists()) else { return };
    if lists.files.len() < 2 {
        return app.tell("There is only one list", false);
    }
    let computers = about::computers(&lists.files);
    let answers = computers.into_iter().map(|(name, text, hint)| {
        let text = match text.as_str() {
            "This one" => "Only this computer".into(),
            "All" => "All computers".into(),
            _ => text,
        };
        Answer::new(name, text, hint)
    });
    let menu = Menu::choose("For which computers", answers.collect(), |app, name| {
        change(app, |line| line.list = name.into(), |next| next.list = Some(name.into()));
    });
    app.menu = Some(menu.at(&line.list));
}

/// Makes the first list, if there is none.
fn make_list(app: &mut App) {
    let (Home::NoList(proposal), Some(place)) = (&app.data.home, app.data.place.clone()) else { return };
    if proposal.is_made {
        return app.tell("The file is there. Now a line has to lead to it", false);
    }
    let proposal = proposal.clone();
    let title = format!("Make {}?", proposal.name);
    let text = format!("After that, the file next to it needs this line: {}", proposal.line);
    let make = move |app: &mut App| match proposal.make(&place) {
        Ok(()) => {
            app.tell(format!("Made {}", proposal.name), false);
            app.load(false);
        }
        Err(error) => app.tell(format!("{error:#}"), true),
    };
    app.menu = Some(Menu::confirm(title, text, "Make it", make));
}
