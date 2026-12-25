//! How long everything took the last times. The history knows it, and only with that can anybody say how long the same
//! will take now.

use std::{collections::HashMap, mem::discriminant, time::Duration};

use super::{
    history::{End, History, Task},
    live::{Item, ItemKind, ItemState, State},
    prepare,
};

/// How many of the last jobs are read. A package that was not built in any of them is as good as new.
const JOBS: usize = 20;
/// A build without a version only writes a few settings or links. That never takes long.
const SMALL: Duration = Duration::from_millis(300);
/// How long a download has to go on until anybody can say how fast it is.
const SETTLES: Duration = Duration::from_secs(3);
/// A build that takes so much longer than the last time will take as long as it wants.
const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Past {
    steps: HashMap<String, Duration>,
    /// Builds by the name of the package.
    builds: HashMap<String, Duration>,
}

impl Past {
    /// What the history knows about jobs like this one.
    pub fn read(history: &History, task: &Task) -> Self {
        let mut past = Self::default();
        let records = history.list().into_iter().filter(|record| record.end == End::Worked);
        for record in records.take(JOBS) {
            let live = history.picture(&record);
            past.add(&live.lock(), discriminant(&record.subject.task) == discriminant(task));
        }
        past
    }

    /// Adds an older job. What is known already is newer.
    fn add(&mut self, state: &State, is_alike: bool) {
        if is_alike && self.steps.is_empty() {
            let times = state.steps.iter().filter_map(|step| Some((step.name.to_string(), step.took?)));
            self.steps.extend(times);
        }
        let builds = state.items.iter().filter(|item| item.kind == ItemKind::Build);
        for (item, took) in builds.filter_map(|item| Some((item, item.took?))) {
            if item.state == ItemState::Done {
                self.builds.entry(item.name.clone()).or_insert(took);
            }
        }
    }

    /// How long a step took.
    pub fn step(&self, name: &str) -> Option<Duration> {
        self.steps.get(name).copied()
    }

    /// How long a build took. Only what nobody has built here yet is not known.
    pub fn build(&self, item: &Item) -> Option<Duration> {
        self.builds.get(&item.name).copied().or_else(|| item.version.is_empty().then_some(SMALL))
    }

    /// How long the step that loads and builds will still take. `None` if nobody can know.
    pub fn left(&self, state: &State) -> Option<Duration> {
        state.active_step().filter(|step| step.name == prepare::BUILD)?;
        let (fetched, fetches) = state.count(ItemKind::Download);
        let loading = if fetched < fetches { loading(state)?.as_secs_f64() } else { 0.0 };
        let (mut running, mut waiting, mut at_once) = (0.0_f64, 0.0, 0);
        for item in state.items.iter().filter(|item| item.kind == ItemKind::Build) {
            match item.state {
                ItemState::Active => {
                    let spent = item.since.map_or(Duration::ZERO, |since| since.elapsed());
                    let known = self.build(item)?;
                    if spent > known * 3 / 2 + PATIENCE {
                        return None;
                    }
                    running = running.max(known.as_secs_f64() - spent.as_secs_f64());
                    at_once += 1;
                }
                ItemState::Waiting => waiting += self.build(item)?.as_secs_f64(),
                _ => {}
            }
        }
        // Builds go on while something loads, but most of them wait for the last parts.
        let seconds = loading.max(running) + waiting / f64::from(at_once.max(1));
        Some(Duration::from_secs_f64(seconds))
    }
}

/// How long the downloads of the current step still take. The first seconds say nothing about that.
pub fn loading(state: &State) -> Option<Duration> {
    let (done, all) = state.count(ItemKind::Download);
    if done == all {
        return None;
    }
    let missing = state.to_receive.checked_sub(state.received).filter(|missing| *missing > 0)?;
    let speed = state.average().filter(|_| state.loading_for() >= SETTLES)?;
    // The last seconds count as much as all others together.
    let speed = state.speed().map_or(speed, |now| (now + speed) / 2.0);
    Some(Duration::from_secs_f64(missing as f64 / speed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::live::Live;

    fn build(name: &str, version: &str, state: ItemState, took: u64) -> Item {
        Item {
            name: name.into(),
            version: version.into(),
            kind: ItemKind::Build,
            state,
            took: (took > 0).then(|| Duration::from_secs(took)),
            ..Item::default()
        }
    }

    fn loading(items: Vec<Item>) -> Live {
        let live = Live::new(&prepare::STEPS);
        live.step(prepare::BUILD, "");
        live.lock().items = items;
        live
    }

    #[test]
    fn the_newest_job_counts() {
        let mut past = Past::default();
        let job = |took| State { items: vec![build("mesa", "26.3", ItemState::Done, took)], ..State::default() };
        let mut failed = job(2);
        failed.items[0].state = ItemState::Failed;
        for state in [failed, job(300), job(200)] {
            past.add(&state, false);
        }
        assert_eq!(past.build(&build("mesa", "26.4", ItemState::Waiting, 0)), Some(Duration::from_secs(300)));
        assert_eq!(past.build(&build("helix", "26.01", ItemState::Waiting, 0)), None);
        assert_eq!(past.build(&build("etc", "", ItemState::Waiting, 0)), Some(SMALL));
    }

    #[test]
    fn what_is_left() {
        let mut past = Past::default();
        let done = |name: &str, took| build(name, "1", ItemState::Done, took);
        past.add(&State { items: vec![done("mesa", 60), done("mpv", 20)], ..State::default() }, false);
        let waiting = |name: &str| build(name, "2", ItemState::Waiting, 0);
        let left = |items| past.left(&loading(items).lock());
        assert_eq!(left(vec![waiting("mesa"), waiting("mpv")]), Some(Duration::from_secs(80)));
        // Nobody knows how long this one takes.
        assert_eq!(left(vec![waiting("mesa"), waiting("helix")]), None);
        assert_eq!(left(vec![done("helix", 0)]), Some(Duration::ZERO));
        assert_eq!(past.left(&Live::new(&prepare::STEPS).lock()), None);
    }

    #[test]
    fn steps_weigh_what_they_took() {
        let mut past = Past::default();
        let old = loading(Vec::new());
        for (step, took) in old.lock().steps.iter_mut().zip([10, 30, 59, 1]) {
            step.took = Some(Duration::from_secs(took));
        }
        past.add(&old.lock(), true);
        let live = Live::new(&prepare::STEPS);
        live.remember(past);
        let weights: Vec<f64> = live.lock().steps.iter().map(|step| step.weight()).collect();
        assert_eq!(weights, [10.0, 30.0, 59.0, 6.0]);
    }
}
