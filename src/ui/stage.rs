//! What a job shows while it runs: the lyrics of its steps with their details, the logo that grows with the packages, and
//! how fast they arrive.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use gtk::{Align, glib, prelude::*, subclass::prelude::*};

use super::{
    Look,
    drawings::{Blocks, Graph},
    logo::{Logo, Mode, decoded},
    look,
    ticker::Ticker,
    verses::Verses,
    widgets::{card, column, label, line, px, pxf, titled},
    words,
};
use crate::engine::{
    live::{Doing, Item, ItemKind, ItemState, Line, Live, State, Step, StepState},
    nixlog::{duration, figure},
    prepare,
};

/// How many packages are shown by name while they are worked on.
const LANES: usize = 4;
/// The most sources that are listed.
const SOURCES: usize = 8;
/// What is over in a blink would only make the lines jump. So whatever has lasted this long gets a line first, and it
/// keeps the line for a moment when it is done.
const STAYS: Duration = Duration::from_millis(220);
const LEAVES: Duration = Duration::from_millis(600);
/// How long a name needs to be decoded, in seconds.
const DECODES: f64 = 0.5;

/// A job on the page. It stays the same as long as the job runs, so that nothing flickers and every spring can swing out.
pub struct Stage {
    pub frame: Frame,
    verses: Verses,
    bodies: Vec<Body>,
    logo: Logo,
    count: gtk::Label,
    network: Option<Network>,
    live: Live,
    look: Rc<Look>,
    is_narrow: bool,
    is_closed: Cell<bool>,
}

impl Stage {
    pub fn new(live: &Live, arrives: bool) -> Self {
        let steps = live.lock().steps.clone();
        let titles: Vec<&str> = steps.iter().map(|step| &*step.name).collect();
        let verses = Verses::new(&titles, arrives);
        let bodies: Vec<Body> = titles.iter().map(|name| Body::of(name)).collect();
        for (at, body) in bodies.iter().enumerate() {
            body.put_into(verses.body(at));
        }
        let loads = titles.contains(&prepare::BUILD);
        let title = match () {
            () if loads => "Packages",
            () if titles.contains(&prepare::SWITCH) => "System",
            () => "Store",
        };
        let logo = Logo::new();
        logo.set_vexpand(true);
        let count = label("", &["mono", "quiet"]);
        let inside = card(0.0);
        inside.set_vexpand(true);
        inside.append(&logo);
        let picture = titled(title, Some(count.upcast_ref()), &inside);
        let network = loads.then(Network::new);
        let frame = Frame::new(&verses, &picture, network.as_ref().map(|network| &network.frame));
        let (look, is_narrow) = (look(), super::narrow());
        let live = live.clone();
        Self {
            frame,
            verses,
            bodies,
            logo,
            count,
            network,
            live,
            look,
            is_narrow,
            is_closed: Cell::default(),
        }
    }

    /// Whether this still fits to the job and to the way everything looks.
    pub fn fits(&self, live: &Live) -> bool {
        self.live.is(live) && Rc::ptr_eq(&self.look, &look()) && self.is_narrow == super::narrow()
    }

    /// Where the details of a step belong, for something else than its progress.
    pub fn body(&self, step: usize) -> &gtk::Box {
        self.verses.body(step)
    }

    /// The last line, once everything is done.
    pub fn close(&self, text: &str) {
        self.verses.close(text);
        self.is_closed.set(true);
    }

    pub fn without_picture(&self) {
        self.frame.hide_pictures();
    }

    /// Runs many times in a second, so it only touches what is different.
    pub fn show(&self, state: &State) {
        for (at, step) in state.steps.iter().enumerate() {
            let part = (step.state == StepState::Active).then(|| state.step_fraction()).flatten();
            self.verses.tell(at, step.state, part, &note(step));
            if step.state == StepState::Active {
                let has_network =
                    self.network.as_ref().is_some_and(|network| network.frame.is_child_visible());
                self.bodies[at].show(state, step, self.verses.room(), has_network);
            }
        }
        self.draw(state);
        if let Some(network) = &self.network {
            network.show(state);
        }
    }

    fn draw(&self, state: &State) {
        let is_cleaning = state.items.first().is_some_and(|item| item.kind == ItemKind::Delete);
        let mode = match state.active_step().map(|step| &*step.name) {
            None if self.is_closed.get() => Mode::Done,
            _ if is_cleaning => {
                // Without knowing how much there is, it gets smaller and smaller, but never goes completely.
                let gone = state.count(ItemKind::Delete).0 as f64;
                Mode::Melting(state.fraction.unwrap_or(0.8 * gone / (gone + 1000.0)))
            }
            None => Mode::Growing,
            Some("Look around" | prepare::COMPARE | prepare::SWITCH) => Mode::Shining,
            Some(prepare::PASSWORD) => Mode::Done,
            Some(prepare::BUILD) if !state.items.is_empty() => Mode::Growing,
            Some(_) => Mode::Looking,
        };
        if mode == Mode::Growing {
            self.logo.show(&state.items);
        }
        self.logo.set_mode(mode);
        let (fetched, fetches) = state.count(ItemKind::Download);
        let (built, builds) = state.count(ItemKind::Build);
        let gone = state.count(ItemKind::Delete).0;
        let text = match (fetches + builds, gone) {
            (0, 0) => String::new(),
            (0, gone) => format!("{} gone", figure(gone)),
            (all, _) => format!("{} / {}", figure(fetched + built), figure(all)),
        };
        self.count.set_visible(!text.is_empty());
        set(&self.count, &text);
    }
}

/// What stands beside the title of a step.
fn note(step: &Step) -> String {
    let time = step.time().filter(|time| time.as_secs() > 0).map(duration);
    match step.state {
        StepState::Waiting => String::new(),
        StepState::Skipped => "Not needed".into(),
        StepState::Active => time.unwrap_or_default(),
        StepState::Failed => time
            .map(
                |time| {
                    if super::narrow() { format!("After {time}") } else { format!("Stopped after {time}") }
                },
            )
            .unwrap_or_default(),
        StepState::Done => match time {
            Some(time) if !step.result.is_empty() => format!("{}, {time}", step.result),
            Some(time) => time,
            None => step.result.clone(),
        },
    }
}

/// Labels ask for a new layout whenever they are set, even if nothing is different.
fn set(label: &gtk::Label, text: &str) {
    if label.text() != text {
        label.set_label(text);
    }
}

/// "6.2 of 20.1 GB"
fn part_of(done: u64, all: u64) -> String {
    let all_words = words::size(all);
    let done_words = words::size(done.min(all));
    match (done_words.split_once(' '), all_words.split_once(' ')) {
        (Some((number, unit)), Some((_, other))) if unit == other => format!("{number} of {all_words}"),
        _ => format!("{done_words} of {all_words}"),
    }
}

fn speed(bytes: f64) -> String {
    format!("{}/s", words::size(bytes as u64))
}

/// The one number that matters, with two lines of words beside it.
struct Head {
    row: gtk::Box,
    number: gtk::Label,
    first: gtk::Label,
    second: gtk::Label,
}

impl Head {
    fn new() -> Self {
        let row = line(18.0);
        let number = label("", &["percent"]);
        number.set_ellipsize(gtk::pango::EllipsizeMode::None);
        number.set_visible(false);
        let words = column(1.0);
        words.set_valign(Align::Center);
        words.set_hexpand(true);
        let (first, second) = (label("", &["heading"]), label("", &["dim", "version"]));
        words.append(&first);
        words.append(&second);
        row.append(&number);
        row.append(&words);
        Self { row, number, first, second }
    }

    fn show(&self, number: &str, first: &str, second: &str) {
        self.number.set_visible(!number.is_empty());
        // Room for one more digit from the start, so that the words do not move with every second number.
        let letters = number.chars().count() as i32;
        if self.number.width_chars() < letters {
            self.number.set_width_chars(letters);
        }
        set(&self.number, number);
        set(&self.first, first);
        self.pause(second);
    }

    /// Says something else in the second line.
    fn pause(&self, text: &str) {
        self.second.set_visible(!text.is_empty());
        set(&self.second, text);
    }
}

/// The details of a step.
enum Body {
    Sources(Sources),
    Load(Box<Load>),
    Count(Count),
    /// A sentence, and what is happening line by line.
    Lines(Head, Ticker),
}

impl Body {
    fn of(name: &str) -> Self {
        match name {
            prepare::LOOK_UP => Self::Sources(Sources::new()),
            prepare::BUILD => Self::Load(Box::new(Load::new())),
            prepare::WORK_OUT | "Delete" | "Link the same files" => Self::Count(Count::new()),
            _ => Self::Lines(Head::new(), Ticker::new(6)),
        }
    }

    fn put_into(&self, place: &gtk::Box) {
        match self {
            Self::Sources(sources) => {
                place.append(&sources.head.row);
                place.append(&sources.frame);
            }
            Self::Load(load) => {
                place.append(&load.head.row);
                place.append(&load.blocks.area);
                place.append(&load.figures);
                place.append(&load.frame);
            }
            Self::Count(count) => {
                place.append(&count.head.row);
                place.append(&count.blocks.area);
                place.append(&count.ticker);
            }
            Self::Lines(head, ticker) => {
                place.append(&head.row);
                place.append(ticker);
            }
        }
    }

    fn head(&self) -> &Head {
        match self {
            Self::Sources(sources) => &sources.head,
            Self::Load(load) => &load.head,
            Self::Count(count) => &count.head,
            Self::Lines(head, _) => head,
        }
    }

    fn show(&self, state: &State, step: &Step, room: i32, has_network: bool) {
        // In sizes at 100%, as everything else here.
        let room = room as f32 / pxf(1.0);
        match self {
            Self::Sources(sources) => sources.show(state, step, room),
            Self::Load(load) => load.show(state, room, has_network),
            Self::Count(count) => count.show(state, step, room),
            Self::Lines(head, ticker) => {
                let about = if step.name == prepare::PASSWORD { "Your desktop asks for it" } else { "" };
                head.show("", &state.now, about);
                ticker.set_visible(step.told > 0 && room > 200.0);
                ticker.show(step);
            }
        }
        if let Some(pause) = state.pause() {
            self.head().pause(&pause);
        }
    }
}

struct Source {
    row: gtk::Box,
    name: gtk::Label,
    revision: gtk::Label,
    doing: gtk::Label,
}

/// Where the new system comes from, and what of it is here already.
struct Sources {
    head: Head,
    frame: gtk::Widget,
    count: gtk::Label,
    rows: Vec<Source>,
}

impl Sources {
    fn new() -> Self {
        let list = card(6.0);
        let count = label("", &["mono", "quiet"]);
        let rows = (0..SOURCES)
            .map(|_| {
                let row = line(16.0);
                let name = label("", &[]);
                name.set_hexpand(true);
                let revision = label("", &["mono", "quiet"]);
                revision.set_ellipsize(gtk::pango::EllipsizeMode::None);
                let doing = label("", &["caption"]);
                doing.set_width_chars(11);
                doing.set_xalign(1.0);
                for part in [&name, &revision, &doing] {
                    row.append(part);
                }
                list.append(&row);
                Source { row, name, revision, doing }
            })
            .collect();
        let frame = titled("Sources", Some(count.upcast_ref()), &list);
        Self { head: Head::new(), frame, count, rows }
    }

    fn show(&self, state: &State, step: &Step, room: f32) {
        let speed = state.speed().filter(|speed| *speed > 1000.0).map(speed);
        let is_loading = step.lines.iter().any(|line| line.doing == Doing::Downloading);
        let second = match (state.received, speed) {
            (0, _) => String::new(),
            (bytes, Some(speed)) if is_loading => format!("{} so far, {speed}", words::size(bytes)),
            (bytes, _) => format!("{} downloaded", words::size(bytes)),
        };
        self.head.show("", &state.now, &second);
        let fits = (((room - 120.0) / 28.0).max(0.0) as usize).min(SOURCES);
        self.frame.set_visible(!step.lines.is_empty() && fits > 0);
        let done = step.lines.iter().filter(|line| line.doing == Doing::Done).count();
        set(&self.count, &format!("{done} / {}", step.lines.len()));
        for (at, source) in self.rows.iter().enumerate() {
            let entry = step.lines.get(at).filter(|_| at < fits);
            source.row.set_visible(entry.is_some());
            if let Some(entry) = entry {
                source.show(entry);
            }
        }
    }
}

impl Source {
    fn show(&self, entry: &Line) {
        set(&self.name, &entry.name);
        let (before, after) = entry.detail.split_once(" → ").unwrap_or(("", &entry.detail));
        // The new revision is unknown until its source is here.
        let is_open = matches!(entry.doing, Doing::Downloading | Doing::Unpacking | Doing::Copying);
        let after = if is_open && look().animations { decoded(after, 0.0) } else { after.to_string() };
        let has_both = !before.is_empty() && !super::narrow();
        set(&self.revision, &if has_both { format!("{before} → {after}") } else { after });
        set(
            &self.doing,
            match entry.doing {
                Doing::Nothing => "",
                Doing::Downloading => "Downloading",
                Doing::Unpacking => "Unpacking",
                Doing::Copying => "Copying",
                Doing::Done => "Here",
            },
        );
        if entry.doing == Doing::Done {
            self.doing.add_css_class("good")
        }
    }
}

/// Something that is counted: files that are read, parts that are deleted.
struct Count {
    head: Head,
    blocks: Blocks,
    ticker: Ticker,
}

impl Count {
    fn new() -> Self {
        Self { head: Head::new(), blocks: Blocks::new(14.0), ticker: Ticker::new(5) }
    }

    fn show(&self, state: &State, step: &Step, room: f32) {
        let (done, all) = state.counted;
        let gone = state.count(ItemKind::Delete).0;
        match &*step.name {
            prepare::WORK_OUT if done > 0 => {
                let about = if all > 0 { format!("of about {}", figure(all)) } else { String::new() };
                let first = if state.fraction.is_some_and(|part| part < 0.97) || all == 0 {
                    if super::narrow() { "files read" } else { "files of the configuration read" }
                } else {
                    state.now.as_str()
                };
                self.head.show(&figure(done), first, &about);
            }
            "Delete" => {
                let of = if state.to_receive > 0 {
                    format!("of about {}, {} parts", words::size(state.to_receive), figure(gone))
                } else {
                    format!("{} parts", figure(gone))
                };
                self.head.show(&words::size(state.received), "freed", &of);
            }
            "Link the same files" if all > 0 => {
                let first = format!("{} of {} packages", figure(done), figure(all));
                let freed = format!("{} freed so far", words::size(state.received));
                self.head.show(&percent(state.fraction), &first, &freed);
            }
            _ => self.head.show("", &state.now, ""),
        }
        self.blocks.area.set_visible(state.fraction.is_some());
        self.blocks.show(state.fraction.unwrap_or(0.0));
        self.ticker.set_visible(step.told > 0 && room > 230.0);
        self.ticker.show(step);
    }
}

fn percent(part: Option<f64>) -> String {
    format!("{} %", (part.unwrap_or(0.0) * 100.0).floor())
}

/// The packages of a new system on their way.
struct Load {
    head: Head,
    blocks: Blocks,
    figures: gtk::Box,
    numbers: [(gtk::Label, gtk::Label); 3],
    frame: gtk::Widget,
    busy: gtk::Label,
    lanes: Vec<Lane>,
}

impl Load {
    fn new() -> Self {
        let figures = line(16.0);
        figures.set_homogeneous(true);
        let numbers = [0; 3].map(|_| {
            let pair = column(0.0);
            let (number, name) = (label("", &["figure"]), label("", &["caption"]));
            pair.append(&number);
            pair.append(&name);
            figures.append(&pair);
            (number, name)
        });
        let list = card(12.0);
        let lanes: Vec<Lane> = (0..LANES).map(|_| Lane::new()).collect();
        lanes.iter().for_each(|lane| list.append(&lane.row));
        let busy = label("", &["mono", "quiet"]);
        let frame = titled("In progress", Some(busy.upcast_ref()), &list);
        Self { head: Head::new(), blocks: Blocks::new(14.0), figures, numbers, frame, busy, lanes }
    }

    fn show(&self, state: &State, room: f32, has_network: bool) {
        let (fetched, fetches) = state.count(ItemKind::Download);
        let (built, builds) = state.count(ItemKind::Build);
        let part = state.step_fraction();
        let first = match (fetches, builds) {
            (0, 0) => state.now.clone(),
            (0, _) => format!("{built} of {} built", words::count(builds, "package")),
            _ if state.to_receive == 0 => format!("{fetched} of {}", words::count(fetches, "package")),
            _ => part_of(state.received, state.to_receive),
        };
        let is_loading = fetched < fetches;
        let now = state.speed().filter(|speed| *speed > 1000.0);
        // The first seconds say nothing about how long it will take.
        let is_known = state.active_step().and_then(Step::time).is_some_and(|time| time.as_secs() >= 3);
        let left = now.filter(|_| is_known && is_loading).map(|speed| {
            match (state.to_receive.saturating_sub(state.received) as f64 / speed) as u64 {
                0..4 => "Almost here".to_string(),
                seconds => format!("About {} left", duration(Duration::from_secs(seconds))),
            }
        });
        let second = match (left, now.map(speed)) {
            _ if fetches > 0 && !is_loading && built < builds => {
                format!("Everything is here, {} left to build", builds - built)
            }
            (Some(left), Some(speed)) if !has_network => format!("{speed}, {}", left.to_lowercase()),
            (Some(left), _) => left,
            (None, Some(speed)) if is_loading && !has_network => speed,
            _ => String::new(),
        };
        self.head.show(&if fetches + builds > 0 { percent(part) } else { String::new() }, &first, &second);
        self.head.second.set_visible(true);
        self.blocks.show(part.unwrap_or(0.0));

        let of = |done: usize, all: usize| format!("{} / {}", figure(done), figure(all));
        let unpacked = state.unpacked().min(state.to_unpack.max(state.unpacked()));
        let list = [
            (of(fetched, fetches), "downloaded"),
            (if builds > 0 { of(built, builds) } else { "None".into() }, "built"),
            (
                if super::narrow() {
                    words::size(unpacked)
                } else {
                    part_of(unpacked, state.to_unpack.max(1))
                },
                "unpacked",
            ),
        ];
        for ((number, name), (text, about)) in self.numbers.iter().zip(&list) {
            set(number, text);
            set(name, about);
        }
        self.figures.set_visible(fetches > 0 && room > 150.0);
        self.lanes(state, room - if fetches > 0 { 218.0 } else { 154.0 });
    }

    fn lanes(&self, state: &State, room: f32) {
        let fits = ((room / 54.0).max(0.0) as usize).min(LANES);
        self.frame.set_visible(!state.items.is_empty() && fits > 0);
        let is_active = |item: &&Item| item.state == ItemState::Active;
        let count = state.items.iter().filter(is_active).count();
        self.busy.set_visible(count > 0);
        set(&self.busy, &format!("{count} at once"));
        for (at, lane) in self.lanes.iter().enumerate() {
            lane.row.set_visible(at < fits);
        }
        let lanes = &self.lanes[..fits];
        let is_free = |lane: &&Lane| lane.is_free(state);
        if lanes.iter().any(|lane| is_free(&lane)) {
            let taken: Vec<usize> = lanes.iter().filter_map(|lane| lane.item.get()).collect();
            let mut next: Vec<usize> = (0..state.items.len())
                .filter(|index| {
                    let item = &state.items[*index];
                    item.state == ItemState::Active && !taken.contains(index)
                })
                .collect();
            // What takes the longest comes first, so that the lines keep what they have for a while.
            next.sort_by_key(|index| {
                let item = &state.items[*index];
                let is_new = item.since.is_none_or(|since| since.elapsed() < STAYS);
                (is_new, item.kind != ItemKind::Build, std::cmp::Reverse(item.size))
            });
            for (lane, index) in lanes.iter().filter(is_free).zip(next) {
                lane.take(index);
            }
        }
        lanes.iter().for_each(|lane| lane.show(state));
    }
}

/// One package that is worked on. It keeps its line until it is done, and then until another one needs it.
struct Lane {
    row: gtk::Box,
    name: gtk::Label,
    version: gtk::Label,
    detail: gtk::Label,
    /// A bar for a download, the last words of a build. Both are equally high.
    below: gtk::Stack,
    bar: gtk::ProgressBar,
    said: gtk::Label,
    item: Cell<Option<usize>>,
    since: Cell<Option<Instant>>,
    ended: RefCell<Option<Instant>>,
}

impl Lane {
    fn new() -> Self {
        let row = column(2.0);
        row.add_css_class("lane");
        let words = line(10.0);
        let (name, version) = (label("", &[]), label("", &["mono", "quiet"]));
        let detail = label("", &["mono", "quiet"]);
        detail.set_hexpand(true);
        detail.set_xalign(1.0);
        detail.set_ellipsize(gtk::pango::EllipsizeMode::None);
        for part in [&name, &version, &detail] {
            words.append(part);
        }
        // GTK draws an empty bar much too high.
        let bar = gtk::ProgressBar::builder().valign(Align::Center).fraction(0.01).build();
        let said = label("", &["mono", "quiet"]);
        let below = gtk::Stack::new();
        below.add_child(&bar);
        below.add_child(&said);
        row.append(&words);
        row.append(&below);
        row.set_opacity(0.0);
        let (item, since, ended) = Default::default();
        Self { row, name, version, detail, below, bar, said, item, since, ended }
    }

    fn is_free(&self, state: &State) -> bool {
        let Some(item) = self.item.get().and_then(|index| state.items.get(index)) else { return true };
        if item.state == ItemState::Active {
            return false;
        }
        self.ended.borrow_mut().get_or_insert_with(Instant::now).elapsed() > LEAVES
    }

    fn take(&self, index: usize) {
        self.item.set(Some(index));
        self.since.set(Some(Instant::now()));
        self.ended.replace(None);
    }

    fn show(&self, state: &State) {
        let Some(item) = self.item.get().and_then(|index| state.items.get(index)) else { return };
        let age = self.since.get().map_or(1.0, |since| since.elapsed().as_secs_f64() / DECODES);
        let is_known = age >= 1.0 || !look().animations;
        set(&self.name, &if is_known { item.name.clone() } else { decoded(&item.name, age) });
        set(&self.version, &if is_known { item.version.clone() } else { decoded(&item.version, age) });
        let is_active = item.state == ItemState::Active;
        self.row.set_opacity(if is_active { 1.0 } else { 0.45 });
        let time = item.since.map(|since| duration(item.ended.map_or(since.elapsed(), |end| end - since)));
        let time = time.unwrap_or_default();
        if item.kind == ItemKind::Build {
            self.below.set_visible_child(&self.said);
            let phase = if item.phase.is_empty() { "Building" } else { item.phase };
            set(
                &self.detail,
                &match item.state {
                    ItemState::Active => format!("{phase}  {time}"),
                    ItemState::Failed => "Failed".into(),
                    _ => format!("Built in {time}"),
                },
            );
            // Never without height, or everything below would move.
            set(&self.said, if item.said.is_empty() { " " } else { &item.said });
        } else {
            self.below.set_visible_child(&self.bar);
            set(
                &self.detail,
                &match (item.size, is_active) {
                    (0, _) => String::new(),
                    (size, true) => {
                        format!("{}  {:>4}", part_of(item.done, size), percent(Some(item.fraction())))
                    }
                    (size, false) => words::size(size),
                },
            );
            self.bar.set_fraction(item.fraction().max(0.01));
        }
    }
}

/// How fast everything arrives.
struct Network {
    frame: gtk::Widget,
    now: gtk::Label,
    graph: Graph,
    average: gtk::Label,
    most: gtk::Label,
}

impl Network {
    fn new() -> Self {
        let inside = card(10.0);
        let graph = Graph::new(72.0, |palette| palette.secondary);
        inside.append(&graph.area);
        let below = line(12.0);
        let (average, most) = (label("", &["mono", "quiet"]), label("", &["mono", "quiet"]));
        average.set_hexpand(true);
        below.append(&average);
        below.append(&most);
        inside.append(&below);
        let now = label("", &["mono", "quiet"]);
        let frame = titled("Network", Some(now.upcast_ref()), &inside);
        Self { frame, now, graph, average, most }
    }

    fn show(&self, state: &State) {
        self.graph.show(&state.rates);
        let now = state.rates.last().copied().unwrap_or(0.0);
        set(&self.now, &if now > 1000.0 { speed(now) } else { "Quiet".into() });
        // Both are kept from the step before, so that the place never gets empty again.
        let average = state.average().unwrap_or(0.0);
        if state.fastest < 1000.0 {
            set(&self.average, "Nothing was needed yet");
            return;
        }
        // A download that is over in a blink lies between two beats.
        set(&self.most, &format!("fastest {}", speed(state.fastest.max(average))));
        if average > 1000.0 {
            set(&self.average, &format!("average {}", speed(average)));
        } else if self.average.text().starts_with("Nothing") {
            set(&self.average, "");
        }
    }
}

mod imp {
    use super::*;

    /// Below this width at 100%, the logo stands above the lyrics, and below this height it goes.
    const WIDE: f32 = 640.0;
    const TALL: f32 = 660.0;
    /// Below this height at 100%, there is only room for the logo beside the lyrics.
    const BOTH: f32 = 430.0;
    const GAP: f32 = 32.0;

    /// The lyrics with the pictures beside them, or above them where there is no room for that.
    #[derive(Default)]
    pub struct Frame {
        pub(super) has_pictures: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Frame {
        const NAME: &'static str = "NixManagerStage";
        type Type = super::Frame;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Frame {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Frame {
        fn measure(&self, orientation: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            // It takes the room there is, whatever is in it.
            if orientation == gtk::Orientation::Horizontal {
                (px(200.0), px(900.0), -1, -1)
            } else {
                (px(160.0), px(560.0), -1, -1)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            let children: Vec<gtk::Widget> =
                std::iter::successors(self.obj().first_child(), WidgetExt::next_sibling).collect();
            let [verses, picture, rest @ ..] = children.as_slice() else { return };
            let network = rest.first();
            let gap = px(GAP);
            let (is_wide, has_pictures) = (width >= px(WIDE), self.has_pictures.get());
            let has_picture = has_pictures && (is_wide || height >= px(TALL));
            let has_network = has_pictures && is_wide && height >= px(BOTH);
            picture.set_child_visible(has_picture);
            if let Some(network) = network {
                network.set_child_visible(has_network);
            }
            let place = |widget: &gtk::Widget, x: i32, y: i32, width: i32, height: i32| {
                // Asked first, as GTK wants it.
                let _ = widget.measure(gtk::Orientation::Horizontal, -1);
                widget.size_allocate(&gtk::Allocation::new(x, y, width, height), -1);
            };
            if !has_picture {
                place(verses, 0, 0, width, height);
            } else if is_wide {
                let side = (width - gap) * 2 / 5;
                let left = width - gap - side;
                place(verses, 0, 0, left, height);
                let mut tall = height;
                if let Some(network) = network.filter(|_| has_network) {
                    let own = network.measure(gtk::Orientation::Vertical, side).1;
                    tall -= own + px(16.0);
                    place(network, left + gap, height - own, side, own);
                }
                place(picture, left + gap, 0, side, tall);
            } else {
                let tall = (height * 3 / 10).max(px(230.0));
                place(picture, 0, 0, width, tall);
                place(verses, 0, tall + px(8.0), width, height - tall - px(8.0));
            }
        }
    }
}

glib::wrapper! {
    pub struct Frame(ObjectSubclass<imp::Frame>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Frame {
    fn new(verses: &Verses, picture: &gtk::Widget, network: Option<&gtk::Widget>) -> Self {
        let frame: Self = glib::Object::builder().property("vexpand", true).property("hexpand", true).build();
        frame.imp().has_pictures.set(true);
        verses.set_parent(&frame);
        picture.set_parent(&frame);
        if let Some(network) = network {
            network.set_parent(&frame);
        }
        frame
    }

    fn hide_pictures(&self) {
        self.imp().has_pictures.set(false);
        self.queue_allocate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_are_said_once() {
        assert_eq!(part_of(6_200_000_000, 20_100_000_000), "6.2 of 20.1 GB");
        assert_eq!(part_of(620_000_000, 20_100_000_000), "620.0 MB of 20.1 GB");
        assert_eq!(part_of(5, 5), "5 of 5 bytes");
        assert_eq!(percent(Some(0.999)), "99 %");
    }
}
