//! What a job is doing right now, written by the job and read by the window.

use std::{
    borrow::Cow,
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize, Serializer};

use super::{
    changed::Changed, course::Course, past::Past, prepare, reading::Reading, recorder::Log, silence::Silence,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepState {
    #[default]
    Waiting,
    Active,
    Done,
    /// There was nothing to do.
    Skipped,
    Failed,
}

/// The parts that are not kept are only good while the step runs.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    pub name: Cow<'static, str>,
    #[serde(skip)]
    pub symbol: &'static str,
    pub state: StepState,
    #[serde(skip)]
    started: Option<Instant>,
    pub took: Option<Duration>,
    /// What came out of it, in a few words.
    pub result: String,
    /// What it did, one line for each, the newest last.
    #[serde(skip)]
    pub lines: Vec<Line>,
    /// How many lines there were so far, with those that are gone already.
    #[serde(skip)]
    pub told: usize,
    /// How much of the whole job this is. It stays the same as long as the job runs, or the whole would go back.
    #[serde(skip)]
    weight: Option<f64>,
}

/// Something that a step has done or is about to do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub name: String,
    pub detail: String,
    /// What is being done with it, for things that take a while.
    pub doing: Doing,
}

/// What happens to a source before Nix can read it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Doing {
    #[default]
    Nothing,
    Downloading,
    Unpacking,
    Copying,
    Done,
}

impl Doing {
    fn fraction(self) -> f64 {
        match self {
            Self::Nothing => 0.0,
            Self::Downloading => 0.1,
            Self::Unpacking => 0.35,
            Self::Copying => 0.7,
            Self::Done => 1.0,
        }
    }
}

impl Step {
    pub fn time(&self) -> Option<Duration> {
        self.took.or_else(|| self.started.map(|start| start.elapsed()))
    }

    /// Without another time to compare with, only the step that loads and builds is longer than the others.
    pub fn weight(&self) -> f64 {
        self.weight.unwrap_or(if self.name == prepare::BUILD { 6.0 } else { 1.0 })
    }

    pub fn is_begun(&self) -> bool {
        !matches!(self.state, StepState::Waiting | StepState::Skipped)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemKind {
    #[default]
    Download,
    Build,
    Delete,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemState {
    #[default]
    Waiting,
    Active,
    Done,
    Failed,
}

/// One package that is downloaded, built or deleted. Each of them is a tile in the picture of the job.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub name: String,
    pub version: String,
    /// Which part of the package it is, if that has a name.
    #[serde(skip)]
    pub output: String,
    pub kind: ItemKind,
    pub state: ItemState,
    /// Bytes that are in the store already, and how many it will have there.
    pub done: u64,
    pub size: u64,
    /// The same for the way through the network, where everything is packed.
    pub arrived: u64,
    pub to_arrive: u64,
    /// How long it was worked on. Another job wants to know that before it does the same.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub took: Option<Duration>,
    /// What a build is busy with, in words that people know.
    #[serde(skip)]
    pub phase: &'static str,
    /// The last thing that a build said.
    #[serde(skip)]
    pub said: String,
    #[serde(skip)]
    pub since: Option<Instant>,
    #[serde(skip)]
    pub ended: Option<Instant>,
}

impl Item {
    pub fn fraction(&self) -> f64 {
        match self.state {
            ItemState::Waiting => 0.0,
            ItemState::Active => match (self.arrived, self.to_arrive, self.done, self.size) {
                (arrived, all @ 1.., ..) => (arrived as f64 / all as f64).min(1.0),
                (.., done, all @ 1..) => (done as f64 / all as f64).min(1.0),
                _ => 0.0,
            },
            _ => 1.0,
        }
    }

    /// The name as people should read it, because every part of a package is an item of its own.
    pub fn full_name(&self) -> String {
        if self.output.is_empty() { self.name.clone() } else { format!("{} {}", self.name, self.output) }
    }

    /// How large the download is, or how large it will be in the store if only that is known.
    pub fn weight(&self) -> u64 {
        if self.to_arrive > 0 { self.to_arrive } else { self.size }
    }

    pub fn begin(&mut self) {
        (self.state, self.since) = (ItemState::Active, Some(Instant::now()));
    }

    pub fn end(&mut self, state: ItemState) {
        (self.state, self.ended) = (state, Some(Instant::now()));
        self.took = self.since.map(|since| since.elapsed());
    }
}

/// Something worth telling that happened along the way.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub symbol: &'static str,
    pub text: String,
    pub is_bad: bool,
}

/// The parts that are not kept are only good while the job runs.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub steps: Vec<Step>,
    /// What is happening, in one short sentence.
    #[serde(skip)]
    pub now: String,
    #[serde(serialize_with = "in_order")]
    pub items: Vec<Item>,
    #[serde(skip)]
    places: HashMap<String, usize>,
    #[serde(skip)]
    pub events: Vec<Event>,
    /// How far the current step is, for steps without tiles.
    #[serde(skip)]
    pub fraction: Option<f64>,
    /// Bytes that came over the network, and how many there will be.
    pub received: u64,
    pub to_receive: u64,
    /// Bytes that all downloads have when they are unpacked.
    pub to_unpack: u64,
    /// How fast they came.
    pub course: Course,
    #[serde(skip)]
    speeds: VecDeque<(Instant, u64)>,
    /// When the network was asked for the first of them.
    #[serde(skip)]
    asked: Option<Instant>,
    /// What Nix has read to work out a system.
    #[serde(skip)]
    pub reading: Reading,
    /// How long everything took the last times.
    #[serde(skip)]
    pub past: Arc<Past>,
    /// Files or packages that were looked at, and about how many there are.
    #[serde(skip)]
    pub counted: (usize, usize),
    /// Why nothing seems to happen.
    #[serde(skip)]
    pub silence: Silence,
    /// Whether "Stop" would be a bad idea.
    #[serde(skip)]
    pub is_critical: bool,
    /// What it knows itself to have changed. Everything else is found by looking.
    pub changed: Changed,
    /// Whether something has begun that goes on by itself, and nobody knows yet how it ends.
    pub is_open: bool,
}

/// The picture of a job grows in the order in which everything began. Later only the order says what that was.
fn in_order<S: Serializer>(items: &[Item], to: S) -> Result<S::Ok, S::Error> {
    let mut items: Vec<&Item> = items.iter().collect();
    items.sort_by_key(|item| item.since.or(item.ended));
    items.serialize(to)
}

/// How often it is written down how much has arrived.
const MARK: Duration = Duration::from_millis(400);
/// The speed right now is that of the last seconds, so that a number can be read.
const RECENT: Duration = Duration::from_secs(4);
/// Bytes per second that are as good as none.
const SLOW: f64 = 1000.0;
/// The least share of a step.
const LEAST: f64 = 0.06;
/// How many lines of one step are kept. More than that nobody sees.
const LINES: usize = 60;

/// Shared between the thread that works, the window that shows it and the recorder that writes it down.
#[derive(Clone, Default)]
pub struct Live {
    state: Arc<Mutex<State>>,
    /// Takes everything that other programs say about the work.
    pub log: Log,
}

impl Live {
    pub fn new(steps: &[(&'static str, &'static str)]) -> Self {
        let waiting = |&(name, symbol)| Step { name: Cow::Borrowed(name), symbol, ..Step::default() };
        let state = State { steps: steps.iter().map(waiting).collect(), ..State::default() };
        Self { log: Log::new(), ..Self::from(state) }
    }

    /// Whether both belong to the same job.
    pub fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        // A thread that failed in the middle leaves numbers behind that are at worst a little old.
        self.state.lock().unwrap_or_else(|broken| broken.into_inner())
    }

    /// Goes on to a step and ends the one before.
    pub fn step(&self, name: &str, now: impl Into<String>) {
        let mut state = self.lock();
        state.end_step(StepState::Done);
        let Some(at) = state.steps.iter().position(|step| step.name == name) else { return };
        for step in &mut state.steps[..at] {
            if step.state == StepState::Waiting {
                step.state = StepState::Skipped;
            }
        }
        let step = &mut state.steps[at];
        (step.state, step.started) = (StepState::Active, Some(Instant::now()));
        state.now = now.into();
        state.fraction = None;
        state.counted = (0, 0);
        state.start_loading(name);
        state.silence = Silence::default();
        drop(state);
        self.log.step(name);
    }

    /// Says how long everything took the last times. That gives every step its share of the whole.
    pub fn remember(&self, past: Past) {
        let mut state = self.lock();
        let time = |step: &Step| past.step(&step.name).map(|time| time.as_secs_f64());
        let times: Vec<Option<f64>> = state.steps.iter().map(time).collect();
        if times.iter().all(Option::is_some) {
            let all: f64 = times.iter().flatten().sum();
            for (step, time) in state.steps.iter_mut().zip(times) {
                // Also what takes only a moment can be seen.
                step.weight = time.map(|time| time.max(all * LEAST));
            }
        }
        state.past = Arc::new(past);
    }

    /// Adds a line to what the current step has done.
    pub fn line(&self, name: impl Into<String>, detail: impl Into<String>) {
        self.lock().line(Line { name: name.into(), detail: detail.into(), ..Line::default() });
    }

    /// Says what happens to a source. One that nobody has named before gets a line of its own.
    pub fn source(&self, name: &str, revision: &str, doing: Doing) {
        let mut state = self.lock();
        let Some(step) = state.steps.iter_mut().find(|step| step.state == StepState::Active) else { return };
        let is_it =
            |line: &&mut Line| line.name == name || (!revision.is_empty() && line.detail.ends_with(revision));
        match step.lines.iter_mut().find(is_it) {
            Some(line) => line.doing = doing,
            None => state.line(Line { name: name.into(), detail: revision.into(), doing }),
        }
    }

    /// Says what came out of the current step.
    pub fn result(&self, text: impl Into<String>) {
        let mut state = self.lock();
        if let Some(step) = state.steps.iter_mut().find(|step| step.state == StepState::Active) {
            step.result = text.into();
        }
    }

    pub fn now(&self, text: impl Into<String>) {
        self.lock().now = text.into();
    }

    /// Remembers that something is not as it was before.
    pub fn has_changed(&self, what: Changed) {
        let mut state = self.lock();
        state.changed = state.changed.max(what);
    }

    pub fn tell(&self, symbol: &'static str, text: impl Into<String>, is_bad: bool) {
        self.lock().events.push(Event { symbol, text: text.into(), is_bad });
    }

    /// The end of the job.
    pub fn finish(&self, is_ok: bool) {
        let mut state = self.lock();
        state.end_step(if is_ok { StepState::Done } else { StepState::Failed });
        // Whatever was in the middle of something will never be done.
        for item in state.items.iter_mut().filter(|item| !is_ok && item.state == ItemState::Active) {
            item.state = ItemState::Waiting;
        }
        state.fraction = None;
        state.is_critical = false;
        state.stop_loading();
        state.silence = Silence::default();
    }
}

/// Something that was written down, to be shown once more.
impl From<State> for Live {
    fn from(state: State) -> Self {
        Self { state: Arc::new(Mutex::new(state)), log: Log::default() }
    }
}

impl State {
    /// All that is left to show if only the name of the last step was written down.
    pub fn in_step(name: &str) -> Self {
        let step = Step { name: Cow::Owned(name.into()), state: StepState::Active, ..Step::default() };
        Self { steps: vec![step], ..Self::default() }
    }

    fn end_step(&mut self, end: StepState) {
        if let Some(step) = self.steps.iter_mut().find(|step| step.state == StepState::Active) {
            step.state = end;
            step.took = step.started.map(|start| start.elapsed());
        }
    }

    fn line(&mut self, line: Line) {
        if let Some(step) = self.steps.iter_mut().find(|step| step.state == StepState::Active) {
            if step.lines.len() == LINES {
                step.lines.remove(0);
            }
            step.lines.push(line);
            step.told += 1;
        }
    }

    /// What to say if the job waits for something, or if nobody has heard of it for a while.
    pub fn pause(&self) -> Option<String> {
        let mut active = self.items.iter().filter(|item| item.state == ItemState::Active);
        let is_loading =
            self.items.iter().any(|item| item.state == ItemState::Active && item.kind == ItemKind::Download);
        self.silence.sentence(Instant::now(), active.next().is_some(), is_loading)
    }

    pub fn active_step(&self) -> Option<&Step> {
        self.steps.iter().find(|step| step.state == StepState::Active)
    }

    /// The step that is being done, or the last one that was.
    pub fn last_step(&self) -> Option<&Step> {
        self.steps.iter().rev().find(|step| step.is_begun())
    }

    /// Adds a tile for something in the store, or finds the one that is there.
    pub fn item(&mut self, path: &str, kind: ItemKind) -> &mut Item {
        let place = *self.places.entry(path.to_string()).or_insert_with(|| {
            let (name, version) = super::store::split_name(path);
            let output = super::store::output(path).into();
            self.items.push(Item {
                name: name.into(),
                version: version.into(),
                output,
                kind,
                ..Item::default()
            });
            self.items.len() - 1
        });
        &mut self.items[place]
    }

    /// Bytes that are unpacked already.
    pub fn unpacked(&self) -> u64 {
        let downloads = self.items.iter().filter(|item| item.kind == ItemKind::Download);
        downloads
            .map(|item| if item.state == ItemState::Done { item.size.max(item.done) } else { item.done })
            .sum()
    }

    pub fn count(&self, kind: ItemKind) -> (usize, usize) {
        let of_kind = self.items.iter().filter(|item| item.kind == kind);
        let (mut done, mut all) = (0, 0);
        for item in of_kind {
            all += 1;
            done += usize::from(item.state == ItemState::Done);
        }
        (done, all)
    }

    /// Every step loads something of its own. Only what is known about a download before it starts belongs to it, and
    /// while everything is compared the last one can still be seen.
    fn start_loading(&mut self, step: &str) {
        self.stop_loading();
        if step == prepare::COMPARE {
            return;
        }
        (self.received, self.course) = (0, Course::default());
        if step != prepare::BUILD {
            self.to_receive = 0;
        }
    }

    fn stop_loading(&mut self) {
        if let Some(asked) = self.asked.take() {
            self.course.mark(self.received, asked.elapsed().as_secs_f64());
        }
        self.speeds.clear();
    }

    /// Writes down how much has arrived, to know how fast it is.
    pub fn receive(&mut self, total: u64) {
        let now = Instant::now();
        let asked = *self.asked.get_or_insert(now);
        self.received = total;
        let is_due = |time: &Instant, pause: Duration| now - *time >= pause;
        if self.speeds.back().is_none_or(|(time, _)| is_due(time, MARK)) {
            self.course.mark(total, (now - asked).as_secs_f64());
            self.speeds.push_back((now, total));
            while self.speeds.len() > 2 && is_due(&self.speeds[0].0, RECENT) {
                self.speeds.pop_front();
            }
        }
    }

    /// How long the current step has been loading.
    pub fn loading_for(&self) -> Duration {
        self.asked.map_or(Duration::ZERO, |asked| asked.elapsed())
    }

    /// Bytes per second over all of that time.
    pub fn average(&self) -> Option<f64> {
        let seconds = self.loading_for().as_secs_f64();
        (seconds > 0.7 && self.received > 0).then(|| self.received as f64 / seconds)
    }

    /// Bytes per second over the last seconds. `None` if nothing arrives.
    pub fn speed(&self) -> Option<f64> {
        let (start, before) = self.speeds.front()?;
        let seconds = start.elapsed().as_secs_f64();
        let speed = self.received.saturating_sub(*before) as f64 / seconds;
        (seconds > 0.7 && speed >= SLOW).then_some(speed)
    }

    /// How much of the whole job is done.
    pub fn progress(&self) -> f64 {
        let all: f64 = self.steps.iter().map(Step::weight).sum();
        let done: f64 = self.steps.iter().map(|step| step.weight() * self.part(step)).sum();
        if all > 0.0 { done / all } else { 0.0 }
    }

    /// How much of a step is done.
    pub fn part(&self, step: &Step) -> f64 {
        match step.state {
            StepState::Done | StepState::Skipped => 1.0,
            StepState::Active => self.step_fraction().unwrap_or(0.0),
            _ => 0.0,
        }
    }

    pub fn step_fraction(&self) -> Option<f64> {
        if let Some(step) = self.active_step().filter(|step| step.name == prepare::LOOK_UP) {
            // How large a source is, nobody knows before it is here. The way it takes is always the same.
            let done: f64 = step.lines.iter().map(|line| line.doing.fraction()).sum();
            return (done > 0.0).then(|| done / step.lines.len() as f64);
        }
        // Before the build, the items are only a plan.
        let is_building = self.active_step().is_none_or(|step| step.name == prepare::BUILD);
        if self.fraction.is_some() || self.items.is_empty() || !is_building {
            return self.fraction;
        }
        // Everything counts by the time that it takes. A build can take as long as a thousand downloads, or no time.
        let (mut done, mut all) = (0.0, 0.0);
        for item in self.items.iter().filter(|item| item.kind == ItemKind::Build || self.to_receive == 0) {
            let work = self.past.work(item).as_secs_f64();
            done += work * self.past.part(item);
            all += work;
        }
        if self.to_receive > 0 {
            // One package can be as large as a hundred others, so what arrives is counted in bytes.
            let work = self.past.loading(self.to_receive).as_secs_f64();
            done += work * (self.received as f64 / self.to_receive as f64).min(1.0);
            all += work;
        }
        (all > 0.0).then(|| (done / all).min(0.99))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_follow_each_other() {
        let live = Live::new(&[("Look", "search"), ("Load", "down"), ("Build", "box"), ("Switch", "check")]);
        live.step("Look", "Looking");
        live.step("Build", "Building");
        let states: Vec<_> = live.lock().steps.iter().map(|step| step.state).collect();
        assert_eq!(states, [StepState::Done, StepState::Skipped, StepState::Active, StepState::Waiting]);
        assert_eq!(live.lock().progress(), 0.5);
        live.finish(false);
        assert_eq!(live.lock().steps[2].state, StepState::Failed);
    }

    #[test]
    fn one_tile_for_each_path() {
        let mut state = State::default();
        let path = "/nix/store/00qyr7b83jxs7chgnazgzlncj36812jr-mpv-0.42.0";
        state.item(path, ItemKind::Download).size = 200;
        let item = state.item(path, ItemKind::Download);
        (item.state, item.done) = (ItemState::Active, 50);
        assert_eq!((state.items.len(), state.items[0].name.as_str()), (1, "mpv"));
        assert_eq!(state.step_fraction(), Some(0.25));
    }
}
