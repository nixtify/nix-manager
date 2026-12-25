//! What the page remembers: every number over the last minutes. Where nobody looked, there is a gap.

use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};

use crate::engine::{groups::Group, performance::Moment, processes::Process};

/// The time from one look to the next one, and so from one column to the next.
pub const EVERY: Duration = Duration::from_secs(2);
/// More columns than this fit on no monitor.
const KEPT: usize = 240;

/// One number over time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Course(VecDeque<Option<f32>>);

impl Course {
    fn push(&mut self, value: Option<f64>) {
        self.0.push_back(value.map(|value| value as f32));
        if self.0.len() > KEPT {
            self.0.pop_front();
        }
    }

    /// What it was so many looks ago. Nothing if nobody looked then.
    pub fn back(&self, looks: usize) -> Option<f64> {
        let at = self.0.len().checked_sub(looks + 1)?;
        self.0[at].map(f64::from)
    }

    pub fn now(&self) -> Option<f64> {
        self.back(0)
    }

    /// The highest of the last ones.
    pub fn highest(&self, looks: usize) -> f64 {
        self.0.iter().rev().take(looks).flatten().fold(0.0, |most, value| most.max((*value).into()))
    }
}

/// The courses of one graphics card.
#[derive(Clone, Debug, Default)]
pub struct Card {
    pub busy: Course,
    pub memory: Course,
    pub power: Course,
    pub heat: Course,
}

/// What tells one group from all others, in every look.
pub fn key(group: &Group) -> String {
    format!("{}\n{}", group.family, group.user)
}

/// The same for a single process. Nothing else gets this one, also after its number was given away again.
pub fn process_key(process: &Process) -> String {
    format!("{} {}", process.id.number, process.id.start)
}

/// Everything that the page shows, with how it came to that.
#[derive(Clone, Default)]
pub struct Record {
    /// The last look. Nothing until there was one.
    pub moment: Option<Moment>,
    pub processor: Course,
    pub warmth: Course,
    pub threads: Vec<Course>,
    pub cards: Vec<Card>,
    pub memory: Course,
    /// Read and written, of all disks together.
    pub disks: [Course; 2],
    /// Received and sent, over all networks.
    pub networks: [Course; 2],
    programs: HashMap<String, Course>,
    last: Option<Instant>,
}

impl Record {
    pub fn add(&mut self, moment: Moment, now: Instant) {
        let missed = self.last.map_or(0, |last| looks(now.duration_since(last))).min(KEPT);
        self.last = Some(now);
        for _ in 0..missed {
            self.each(&mut |course| course.push(None));
        }
        self.threads.resize_with(moment.threads.len(), Course::default);
        self.cards.resize_with(moment.graphics.len(), Card::default);
        // Without anything to compare with, it is how busy something was since the computer started, and not now.
        let exact = |value: f64| moment.is_exact.then_some(value);
        self.processor.push(exact(moment.processor));
        self.warmth.push(moment.heat.whole);
        for (course, value) in self.threads.iter_mut().zip(&moment.threads) {
            course.push(exact(*value));
        }
        for (card, now) in self.cards.iter_mut().zip(&moment.graphics) {
            // Some cards do not tell how busy they are, but what the programs of the user do with them is known.
            card.busy.push(exact(now.load.map_or(now.own, |load| load.busy)));
            card.memory.push(now.load.map(|load| load.memory.0 as f64));
            card.power.push(now.details.power);
            card.heat.push(now.details.hot_spot.or(now.load.and_then(|load| load.temperature)));
        }
        self.memory.push(Some(moment.memory.used as f64));
        let sum = |all: &mut dyn Iterator<Item = f64>| exact(all.sum());
        self.disks[0].push(sum(&mut moment.disks.iter().map(|disk| disk.read)));
        self.disks[1].push(sum(&mut moment.disks.iter().map(|disk| disk.written)));
        self.networks[0].push(sum(&mut moment.networks.iter().map(|one| one.received)));
        self.networks[1].push(sum(&mut moment.networks.iter().map(|one| one.sent)));
        let mut before = std::mem::take(&mut self.programs);
        for group in &moment.groups {
            let key = key(group);
            let mut course = before.remove(&key).unwrap_or_default();
            course.push(exact(group.usage.processor));
            self.programs.insert(key, course);
        }
        self.moment = Some(moment);
    }

    pub fn program(&self, key: &str) -> Option<&Course> {
        self.programs.get(key)
    }

    fn each(&mut self, act: &mut dyn FnMut(&mut Course)) {
        let cards = self.cards.iter_mut();
        let cards =
            cards.flat_map(|card| [&mut card.busy, &mut card.memory, &mut card.power, &mut card.heat]);
        [&mut self.processor, &mut self.warmth, &mut self.memory]
            .into_iter()
            .chain(&mut self.threads)
            .chain(cards)
            .chain(&mut self.disks)
            .chain(&mut self.networks)
            .chain(self.programs.values_mut())
            .for_each(act);
    }
}

/// How many looks are missing if the last one was so long ago.
fn looks(passed: Duration) -> usize {
    let looks = passed.as_secs_f64() / EVERY.as_secs_f64();
    // A look that comes a little late is not a gap.
    if looks < 1.75 { 0 } else { looks.round() as usize - 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::processes::Usage;

    fn moment(is_exact: bool, processor: f64) -> Moment {
        let threads = vec![processor; 2];
        let usage = Usage { processor, ..Usage::default() };
        let group = Group { family: "firefox".into(), user: "demo".into(), usage, ..Group::default() };
        Moment { is_exact, processor, threads, groups: vec![group], ..Moment::default() }
    }

    #[test]
    fn time_without_a_look_is_a_gap() {
        let (mut record, start) = (Record::default(), Instant::now());
        record.add(moment(false, 0.9), start);
        record.add(moment(true, 0.5), start + EVERY / 2);
        record.add(moment(true, 0.25), start + EVERY * 2);
        // Nobody looked for a while, and the look after that does not know what happened.
        record.add(moment(false, 0.9), start + EVERY * 5);
        record.add(moment(true, 1.0), start + EVERY * 6);
        let all: Vec<_> = (0..8).map(|back| record.processor.back(back)).collect();
        assert_eq!(all, [Some(1.0), None, None, None, Some(0.25), Some(0.5), None, None]);
        assert_eq!(record.threads[1].back(4), Some(0.25));
        assert_eq!(record.program("firefox\ndemo").unwrap().back(4), Some(0.25));
        assert_eq!((record.processor.highest(3), record.processor.highest(10)), (1.0, 1.0));
    }

    #[test]
    fn late_is_not_missing() {
        let looks = |tenths: u64| super::looks(Duration::from_millis(tenths * 100));
        assert_eq!([20, 34, 36, 40, 60, 600].map(looks), [0, 0, 1, 1, 2, 29]);
    }

    #[test]
    fn what_is_gone_is_forgotten() {
        let (mut record, start) = (Record::default(), Instant::now());
        record.add(moment(true, 0.5), start);
        record.add(Moment { is_exact: true, ..Moment::default() }, start + EVERY);
        assert_eq!(record.program("firefox\ndemo"), None);
        for _ in 0..2 * KEPT {
            record.add(moment(true, 0.5), start + EVERY);
        }
        assert_eq!(record.processor.0.len(), KEPT);
    }
}
