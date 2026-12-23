//! What a job is doing right now, written by the job and read by the window.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Waiting,
    Active,
    Done,
    /// There was nothing to do.
    Skipped,
    Failed,
}

#[derive(Clone, Debug)]
pub struct Step {
    pub name: &'static str,
    pub symbol: &'static str,
    pub state: StepState,
    started: Option<Instant>,
    pub took: Option<Duration>,
    /// What came out of it, in a few words.
    pub result: String,
    /// What it did, one line for each, the newest last.
    pub lines: Vec<Line>,
}

/// Something that a step has done or is about to do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub name: String,
    pub detail: String,
}

impl Step {
    pub fn time(&self) -> Option<Duration> {
        self.took.or_else(|| self.started.map(|start| start.elapsed()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Download,
    Build,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemState {
    Waiting,
    Active,
    Done,
    Failed,
}

/// One package that is downloaded, built or deleted. Each of them is a tile in the picture of the job.
#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    pub version: String,
    pub kind: ItemKind,
    pub state: ItemState,
    pub done: u64,
    pub size: u64,
    /// What a build is busy with, in words that people know.
    pub phase: &'static str,
    /// The last thing that a build said.
    pub said: String,
    pub since: Option<Instant>,
    pub ended: Option<Instant>,
}

impl Item {
    pub fn fraction(&self) -> f64 {
        match self.state {
            ItemState::Waiting => 0.0,
            ItemState::Active if self.size > 0 => (self.done as f64 / self.size as f64).min(1.0),
            ItemState::Active => 0.0,
            _ => 1.0,
        }
    }
}

/// Something worth telling that happened along the way.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub symbol: &'static str,
    pub text: String,
    pub is_bad: bool,
}

#[derive(Default)]
pub struct State {
    pub steps: Vec<Step>,
    /// What is happening, in one short sentence.
    pub now: String,
    pub items: Vec<Item>,
    places: HashMap<String, usize>,
    pub events: Vec<Event>,
    /// How far the current step is, for steps without tiles.
    pub fraction: Option<f64>,
    /// Bytes that came over the network, and how many there will be.
    pub received: u64,
    pub to_receive: u64,
    /// Bytes that all downloads have when they are unpacked.
    pub to_unpack: u64,
    speeds: VecDeque<(Instant, u64)>,
    /// Bytes per second over the last minutes, one number for each beat of `RATE`.
    pub rates: Vec<f64>,
    rated: Option<(Instant, u64)>,
    /// Files or packages that were looked at, and about how many there are.
    pub counted: (usize, usize),
    /// Whether "Stop" would be a bad idea.
    pub is_critical: bool,
}

/// How often the speed of downloads is written down.
const RATE: Duration = Duration::from_millis(400);
/// How many of these are kept.
const RATES: usize = 90;
/// How many lines of one step are kept. More than that nobody sees.
const LINES: usize = 60;

/// Shared between the thread that works and the window that shows it.
#[derive(Clone, Default)]
pub struct Live(Arc<Mutex<State>>);

impl Live {
    pub fn new(steps: &[(&'static str, &'static str)]) -> Self {
        let steps = steps
            .iter()
            .map(|&(name, symbol)| Step {
                name,
                symbol,
                state: StepState::Waiting,
                started: None,
                took: None,
                result: String::new(),
                lines: Vec::new(),
            })
            .collect();
        Self(Arc::new(Mutex::new(State { steps, ..State::default() })))
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        // A thread that failed in the middle leaves numbers behind that are at worst a little old.
        self.0.lock().unwrap_or_else(|broken| broken.into_inner())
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
    }

    /// Adds a line to what the current step has done.
    pub fn line(&self, name: impl Into<String>, detail: impl Into<String>) {
        let mut state = self.lock();
        if let Some(step) = state.steps.iter_mut().find(|step| step.state == StepState::Active) {
            if step.lines.len() == LINES {
                step.lines.remove(0);
            }
            step.lines.push(Line { name: name.into(), detail: detail.into() });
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

    pub fn tell(&self, symbol: &'static str, text: impl Into<String>, is_bad: bool) {
        self.lock().events.push(Event { symbol, text: text.into(), is_bad });
    }

    /// The end of the job.
    pub fn finish(&self, is_ok: bool) {
        let mut state = self.lock();
        state.end_step(if is_ok { StepState::Done } else { StepState::Failed });
        state.fraction = None;
        state.is_critical = false;
    }
}

impl State {
    fn end_step(&mut self, end: StepState) {
        if let Some(step) = self.steps.iter_mut().find(|step| step.state == StepState::Active) {
            step.state = end;
            step.took = step.started.map(|start| start.elapsed());
        }
    }

    pub fn active_step(&self) -> Option<&Step> {
        self.steps.iter().find(|step| step.state == StepState::Active)
    }

    /// Adds a tile for something in the store, or finds the one that is there.
    pub fn item(&mut self, path: &str, kind: ItemKind) -> &mut Item {
        let place = *self.places.entry(path.to_string()).or_insert_with(|| {
            let (name, version) = super::store::split_name(path);
            self.items.push(Item {
                name: name.into(),
                version: version.into(),
                kind,
                state: ItemState::Waiting,
                done: 0,
                size: 0,
                phase: "",
                said: String::new(),
                since: None,
                ended: None,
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

    /// Writes down how much has arrived, to know how fast it is.
    pub fn receive(&mut self, total: u64) {
        let now = Instant::now();
        self.received = total;
        if self.speeds.back().is_none_or(|(time, _)| now - *time > Duration::from_millis(250)) {
            self.speeds.push_back((now, total));
            while self.speeds.front().is_some_and(|(time, _)| now - *time > Duration::from_secs(6)) {
                self.speeds.pop_front();
            }
        }
    }

    /// Writes the speed down from time to time, also while nothing arrives.
    pub fn beat(&mut self) {
        let now = Instant::now();
        let (since, before) = *self.rated.get_or_insert((now, self.received));
        let passed = now - since;
        if passed >= RATE {
            if self.rates.len() == RATES {
                self.rates.remove(0);
            }
            self.rates.push(self.received.saturating_sub(before) as f64 / passed.as_secs_f64());
            self.rated = Some((now, self.received));
        }
    }

    /// Bytes per second over the last seconds.
    pub fn speed(&self) -> Option<f64> {
        let (start, before) = self.speeds.front()?;
        let seconds = start.elapsed().as_secs_f64();
        (seconds > 0.7).then(|| self.received.saturating_sub(*before) as f64 / seconds)
    }

    /// How much of the whole job is done. Steps count the same, except for the one with the tiles.
    pub fn progress(&self) -> f64 {
        let weight = |step: &Step| if step.name == "Download and build" { 6.0 } else { 1.0 };
        let all: f64 = self.steps.iter().map(weight).sum();
        let done: f64 = self
            .steps
            .iter()
            .map(|step| match step.state {
                StepState::Done | StepState::Skipped => weight(step),
                StepState::Active => weight(step) * self.step_fraction().unwrap_or(0.0),
                _ => 0.0,
            })
            .sum();
        if all > 0.0 { done / all } else { 0.0 }
    }

    pub fn step_fraction(&self) -> Option<f64> {
        if self.fraction.is_some() || self.items.is_empty() {
            return self.fraction;
        }
        Some(self.items.iter().map(Item::fraction).sum::<f64>() / self.items.len() as f64)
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
