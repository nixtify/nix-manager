//! Which rows the list of programs has, and in which order. Numbers change all the time, but a list that jumps cannot be
//! read, so a row only passes another one if it is clearly ahead.

use std::collections::{BTreeSet, HashMap};

use super::{
    record::{Record, key, process_key},
    traffic::DISK,
    words::percent,
};
use crate::{
    engine::{
        groups::Group,
        origin::Origin,
        performance::Moment,
        processes::{Process, Usage},
    },
    ui::words::{memory, rate},
};

/// The order can change after this many looks, which is every six seconds.
const SELDOM: u32 = 3;
/// How far ahead a row has to be: by this factor, and this part of everything on top.
const AHEAD: (f64, f64) = (1.3, 0.005);
/// All blocks of a row are so much memory.
const FULL: u64 = 10 << 30;
/// So many looks say how busy a program is, so that one short moment does not count.
const RECENT: usize = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    Name,
    #[default]
    Processor,
    Memory,
    Graphics,
    Video,
    Disk,
}

/// What somebody wants to see of the list. It stays while the window is closed.
#[derive(Clone, Default, PartialEq)]
pub struct Wish {
    pub sort: Sort,
    pub sought: String,
    pub is_only_old: bool,
    /// The programs whose processes are shown.
    pub open: BTreeSet<String>,
}

/// One row: a program, or one of its processes below it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub key: String,
    pub name: String,
    /// The number of the process, if this is one.
    pub number: Option<u32>,
    pub count: usize,
    pub is_open: bool,
    pub is_old: bool,
    pub is_halted: bool,
    pub is_own: bool,
    pub usage: Usage,
}

impl Line {
    fn of(group: &Group, is_open: bool) -> Self {
        Self {
            key: key(group),
            name: group.name.clone(),
            number: None,
            count: group.processes.len(),
            is_open,
            is_old: is_old(&group.origin),
            is_halted: group.is_halted(),
            is_own: group.is_own,
            usage: group.usage,
        }
    }

    fn of_process(process: &Process) -> Self {
        Self {
            key: process_key(process),
            name: process.title.to_string(),
            number: Some(process.id.number),
            count: 1,
            is_open: false,
            is_old: is_old(&process.origin),
            is_halted: process.is_halted,
            is_own: process.is_own,
            usage: process.usage,
        }
    }
}

pub fn is_old(origin: &Origin) -> bool {
    matches!(origin, Origin::Old { .. })
}

/// Whether it is what the system has. Of many programs nobody knows that, because they belong to others.
pub fn is_current(origin: &Origin) -> bool {
    matches!(origin, Origin::Current | Origin::Rebuilt)
}

/// Bytes in a second, both ways.
fn traffic(usage: &Usage) -> Option<f64> {
    usage.read.zip(usage.written).map(|(read, written)| read + written)
}

/// What a program needs of one part of the computer, in words, and how much of a row of blocks that fills. Nothing if
/// it needs nothing, so that the eye finds those that do.
pub fn need(usage: &Usage, of: Sort) -> Option<(String, f64)> {
    let part = |part: f64| (part >= 0.0005).then(|| (percent(part), part));
    let bytes = |bytes: u64| (bytes > 0).then(|| (memory(bytes), bytes as f64 / FULL as f64));
    match of {
        Sort::Name => None,
        Sort::Processor => part(usage.processor),
        Sort::Memory => bytes(usage.memory),
        Sort::Graphics => usage.graphics.and_then(part),
        Sort::Video => usage.video_memory.and_then(bytes),
        Sort::Disk => {
            let speed = traffic(usage).filter(|speed| *speed >= 1e3)?;
            Some((rate(speed), (speed / DISK).sqrt()))
        }
    }
}

/// The order of all programs, which goes on from what it was.
#[derive(Default)]
pub struct Ranking {
    order: Vec<String>,
    /// How it is sorted, once there were real numbers for that.
    sort: Option<Sort>,
    looks: u32,
}

impl Ranking {
    /// Puts all programs in order. Where nothing may move, only new ones find a place.
    pub fn sort(&mut self, record: &Record, sort: Sort, may_move: bool) {
        let Some(moment) = &record.moment else { return };
        let worth: HashMap<String, f64> =
            moment.groups.iter().map(|group| (key(group), worth(group, record, sort))).collect();
        let is_new = self.sort != Some(sort);
        self.sort = moment.is_exact.then_some(sort);
        self.looks += 1;
        let mut names: Vec<String> = moment.groups.iter().map(key).collect();
        if sort == Sort::Name {
            // They come in the order of their names, but with capital letters first.
            names.sort_by_key(|name| name.to_lowercase());
            self.order = names;
            return;
        }
        if is_new {
            names.sort_by(|one, other| worth[other].total_cmp(&worth[one]));
            self.order = names;
            return;
        }
        self.order.retain(|key| worth.contains_key(key));
        let known: BTreeSet<String> = self.order.iter().cloned().collect();
        for key in names.into_iter().filter(|key| !known.contains(key)) {
            let place = self.order.iter().position(|other| worth[other] < worth[&key]);
            self.order.insert(place.unwrap_or(self.order.len()), key);
        }
        if may_move && self.looks.is_multiple_of(SELDOM) {
            for at in 1..self.order.len() {
                let mut at = at;
                while at > 0 && is_ahead(worth[&self.order[at]], worth[&self.order[at - 1]]) {
                    self.order.swap(at, at - 1);
                    at -= 1;
                }
            }
        }
    }

    /// The rows for what somebody wants to see.
    pub fn lines(&self, moment: &Moment, wish: &Wish) -> Vec<Line> {
        let groups: HashMap<String, &Group> = moment.groups.iter().map(|group| (key(group), group)).collect();
        let sought = wish.sought.trim().to_lowercase();
        let mut lines = Vec::new();
        for (key, group) in self.order.iter().filter_map(|key| Some((key, *groups.get(key)?))) {
            if wish.is_only_old && !is_old(&group.origin) || !sought.is_empty() && !has(group, &sought) {
                continue;
            }
            let is_open = group.processes.len() > 1 && wish.open.contains(key);
            lines.push(Line::of(group, is_open));
            if is_open {
                lines.extend(group.processes.iter().map(Line::of_process));
            }
        }
        lines
    }
}

fn is_ahead(one: f64, other: f64) -> bool {
    one > other * AHEAD.0 + AHEAD.1
}

/// What a program is sorted by. Everything is a part of what a computer has, so that one distance fits all.
fn worth(group: &Group, record: &Record, sort: Sort) -> f64 {
    let usage = &group.usage;
    // Small programs differ by less than the distance that a row needs to pass another one.
    let part = |bytes: Option<u64>| bytes.unwrap_or(0) as f64 / (4u64 << 30) as f64;
    let need = match sort {
        Sort::Name => 0.0,
        Sort::Processor => recent(record, &key(group)),
        Sort::Memory => part(Some(usage.memory)),
        Sort::Graphics => usage.graphics.unwrap_or(0.0),
        Sort::Video => part(usage.video_memory),
        Sort::Disk => traffic(usage).unwrap_or(0.0) / 1e8,
    };
    // Most programs need nothing of a disk or of the card. Among those, the ones with much memory come first.
    need + part(Some(usage.memory)) / 1e6
}

/// How busy the processor was with a program lately.
fn recent(record: &Record, key: &str) -> f64 {
    let Some(course) = record.program(key) else { return 0.0 };
    let values: Vec<f64> = (0..RECENT).filter_map(|back| course.back(back)).collect();
    values.iter().sum::<f64>() / values.len().max(1) as f64
}

/// Whether a program is meant by what somebody types: its name, its package, its user, or one of its processes.
fn has(group: &Group, sought: &str) -> bool {
    let is_in = |text: &str| text.to_lowercase().contains(sought);
    is_in(&group.name)
        || is_in(&group.family)
        || is_in(&group.user)
        || group.program.version().is_some_and(|(name, _)| is_in(name))
        || group.processes.iter().any(|one| is_in(&one.title) || one.id.number.to_string() == sought)
}

/// The program that works most. The one from before stays until another one is clearly ahead.
pub fn leader(record: &Record, before: Option<&str>) -> Option<String> {
    let groups = record.moment.as_ref()?.groups.iter().filter(|group| !group.is_kernel);
    let work = |group: &Group| recent(record, &key(group)) + group.usage.graphics.unwrap_or(0.0);
    let all: Vec<(String, f64)> = groups.map(|group| (key(group), work(group))).collect();
    let first = all.iter().max_by(|one, other| one.1.total_cmp(&other.1))?;
    let kept = all.iter().find(|(key, _)| Some(key.as_str()) == before);
    Some(kept.filter(|kept| !is_ahead(first.1, kept.1)).unwrap_or(first).0.clone())
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::engine::processes::Id;

    fn group(name: &str, processor: f64) -> Group {
        let process = |number| Process {
            id: Id { number, start: 1 },
            title: format!("{name} {number}").into(),
            ..Process::default()
        };
        let usage = Usage { processor, ..Usage::default() };
        let processes = vec![process(7), process(8)];
        let (family, user) = (name.into(), "demo".into());
        Group { name: name.into(), family, user, usage, processes, ..Group::default() }
    }

    fn look(record: &mut Record, groups: &[(&str, f64)]) {
        let groups = groups.iter().map(|(name, busy)| group(name, *busy)).collect();
        record.add(Moment { is_exact: true, groups, ..Moment::default() }, Instant::now());
    }

    fn names(ranking: &Ranking, record: &Record, wish: &Wish) -> String {
        let lines = ranking.lines(record.moment.as_ref().unwrap(), wish);
        lines.iter().map(|line| line.name.as_str()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_row_passes_another_one_only_if_it_is_clearly_ahead() {
        let (mut record, mut ranking, wish) = (Record::default(), Ranking::default(), Wish::default());
        let mut turn = |groups: &[(&str, f64)], may_move: bool, looks: u32| {
            for _ in 0..looks {
                look(&mut record, groups);
                ranking.sort(&record, Sort::Processor, may_move);
            }
            names(&ranking, &record, &wish)
        };
        assert_eq!(turn(&[("a", 0.1), ("b", 0.2), ("c", 0.0)], true, 1), "b a c");
        assert_eq!(turn(&[("a", 0.22), ("b", 0.2), ("c", 0.0)], true, 9), "b a c");
        assert_eq!(turn(&[("a", 0.5), ("b", 0.2), ("c", 0.9)], false, 9), "b a c");
        assert_eq!(turn(&[("a", 0.5), ("b", 0.2), ("c", 0.9)], true, 3), "c a b");
        // Somebody new does not move the others, and who is gone leaves no hole.
        assert_eq!(turn(&[("a", 0.5), ("c", 0.9), ("d", 0.6)], false, 1), "c d a");
    }

    #[test]
    fn a_program_opens_to_its_processes() {
        let (mut record, mut ranking) = (Record::default(), Ranking::default());
        look(&mut record, &[("firefox", 0.1), ("niri", 0.05)]);
        ranking.sort(&record, Sort::Name, true);
        let mut wish = Wish { sort: Sort::Name, ..Wish::default() };
        assert_eq!(names(&ranking, &record, &wish), "firefox niri");
        wish.open.insert("firefox\ndemo".into());
        let open = "firefox firefox 7 firefox 8";
        assert_eq!(names(&ranking, &record, &wish), format!("{open} niri"));
        let all = format!("{open} niri");
        for (sought, found) in [("NIRI", "niri"), ("niri 8", "niri"), ("8", &all), (" fox", open), ("zz", "")]
        {
            wish.sought = sought.into();
            assert_eq!(names(&ranking, &record, &wish), found, "{sought}");
        }
        wish = Wish { is_only_old: true, ..Wish::default() };
        assert_eq!(names(&ranking, &record, &wish), "");
    }

    #[test]
    fn who_works_most_stays_for_a_while() {
        let mut record = Record::default();
        look(&mut record, &[("a", 0.10), ("b", 0.11)]);
        assert_eq!(leader(&record, None).unwrap(), "b\ndemo");
        assert_eq!(leader(&record, Some("a\ndemo")).unwrap(), "a\ndemo");
        look(&mut record, &[("a", 0.10), ("b", 0.60)]);
        assert_eq!(leader(&record, Some("a\ndemo")).unwrap(), "b\ndemo");
        assert_eq!(leader(&record, Some("gone")).unwrap(), "b\ndemo");
        assert_eq!(leader(&Record::default(), None), None);
    }

    #[test]
    fn what_needs_nothing_says_nothing() {
        let usage = Usage { processor: 0.0004, memory: 410 << 20, graphics: Some(0.0), ..Usage::default() };
        assert_eq!(
            [Sort::Processor, Sort::Graphics, Sort::Disk].map(|of| need(&usage, of)),
            [None, None, None]
        );
        assert_eq!(need(&usage, Sort::Memory), Some(("410 MiB".into(), 410.0 / 10_240.0)));
        let busy = Usage { read: Some(DISK), written: Some(0.0), ..usage };
        assert_eq!(need(&busy, Sort::Disk), Some(("2.6 GB/s".into(), 1.0)));
    }
}
