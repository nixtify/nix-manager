//! The pane of the processor: how busy it was, and what each of its threads does. Large, every core has a line of its
//! own over time.

use std::{cell::Cell, rc::Rc};

use gtk::prelude::*;

use super::{
    columns::{Columns, Scale},
    cores::{Core, Roll, Set, Threads, names},
    device::{Caption, Captions, Device, Figure},
    picture::Picture,
    record::Record,
    words::{self, degrees, percent},
};
use crate::{
    engine::{heat, performance::Moment, processor::About},
    ui::widgets::{column, paragraph, px},
};

/// Of twenty parts of the width, the course has this many.
const COURSE: i32 = 9;
const PARTS: i32 = 20;
/// Without this much room, the cores are below the course.
const BESIDE: f32 = 520.0;

pub struct Processor {
    pub device: Rc<Device>,
    course: Rc<Picture<Columns>>,
    threads: Rc<Picture<Threads>>,
    roll: Rc<Picture<Roll>>,
    warmth: Rc<Picture<Columns>>,
    temperature: Caption,
    more: Captions,
    about: gtk::Label,
    halves: Rc<Halves>,
}

/// The course and the cores, side by side.
struct Halves {
    grid: gtk::Grid,
    left: gtk::Box,
    right: gtk::Box,
    is_below: Cell<bool>,
}

impl Halves {
    fn stand(&self, is_below: bool) {
        for half in [&self.left, &self.right] {
            if half.parent().is_some() {
                self.grid.remove(half);
            }
        }
        let (wide, start, row) = if is_below { (PARTS, 0, 1) } else { (COURSE, COURSE, 0) };
        self.grid.attach(&self.left, 0, 0, wide, 1);
        self.grid.attach(&self.right, start, row, PARTS - start, 1);
        self.right.set_margin_start(if is_below { 0 } else { px(20.0) });
    }

    /// The lines of the cores need all of the width. The columns are fine with half of it.
    fn fit(&self, width: i32, is_large: bool) {
        let is_below = is_large && width < px(BESIDE);
        if self.is_below.replace(is_below) != is_below {
            self.stand(is_below);
        }
    }
}

impl Processor {
    pub fn new(turn: impl Fn() + Clone + 'static) -> Self {
        let device = Device::new("CPU", "Show more about the processor (1)", turn);
        let course = device.picture(Columns::new(|palette| palette.primary, true), 60.0);
        let threads = device.picture(Threads::default(), 60.0);
        let roll = device.picture(Roll::default(), 60.0);
        let warmth = device.picture(Columns::new(|palette| palette.secondary, false), 56.0);
        let (temperature, more, about) =
            (Caption::new("temperature"), Captions::new(), paragraph("", &["quiet"]));
        let left = column(8.0);
        course.area.set_vexpand(true);
        left.append(&course.area);
        for part in [
            temperature.widget.upcast_ref(),
            warmth.area.upcast_ref(),
            more.widget.upcast_ref(),
            about.upcast_ref(),
        ] {
            let part: &gtk::Widget = part;
            left.append(part);
            device.add(part, true);
        }
        let right = column(0.0);
        for (picture, is_for_large) in [(threads.area.clone(), false), (roll.area.clone(), true)] {
            picture.set_vexpand(true);
            right.append(&picture);
            device.add(&picture, is_for_large);
        }
        let grid = gtk::Grid::builder().column_homogeneous(true).vexpand(true).row_spacing(px(12.0)).build();
        let halves = Rc::new(Halves { grid, left, right, is_below: Cell::default() });
        halves.stand(false);
        device.fill(&halves.grid);
        let (own, both) = (Rc::downgrade(&device), Rc::clone(&halves));
        device.follow(&course, move |width| {
            if let Some(device) = own.upgrade() {
                both.fit(width, device.is_large());
            }
        });
        Self { device, course, threads, roll, warmth, temperature, more, about, halves }
    }

    pub fn set_large(&self, is_large: bool) {
        self.device.set_large(is_large);
        self.halves.fit(self.device.pane.width(), is_large);
    }

    pub fn show(&self, record: &Record) {
        let Some(moment) = &record.moment else { return };
        let about = &moment.about.processor;
        let hot = heat::hot(about.limit);
        let heat = moment.heat.whole.map(|heat| (degrees(heat), heat >= hot));
        let now = record.processor.now().map_or("…".into(), percent);
        self.device.set(Figure { heat: heat.clone(), short: now.clone(), now, is_quiet: false });
        self.course.set(&record.processor, Scale::percent());
        self.course.refresh();
        let sets = sets(moment, record, hot);
        if !self.device.is_large() {
            self.threads.set(&sets);
            self.threads.refresh();
            return;
        }
        self.roll.set(&sets);
        self.roll.refresh();
        let has_heat = heat.is_some();
        self.temperature.widget.set_visible(has_heat);
        self.warmth.area.set_visible(has_heat);
        if let Some((text, is_hot)) = heat {
            self.temperature.set("temperature", &text, is_hot);
            let scale = Scale { top: about.limit.unwrap_or(100.0), words: degrees, hot: Some(hot) };
            self.warmth.set(&record.warmth, scale);
            self.warmth.refresh();
        }
        let load = moment.load.map(|[one, five, fifteen]| {
            ("load".to_string(), format!("{one:.2}  {five:.2}  {fifteen:.2}"), false)
        });
        self.more.set(&load.into_iter().chain(words::waiting(moment.pressure.processor)).collect::<Vec<_>>());
        crate::ui::widgets::set_text(&self.about, &sentence(about));
    }
}

/// The threads of every core with what they did, in the groups that they belong to.
fn sets(moment: &Moment, record: &Record, hot: f64) -> Vec<Set> {
    let layout = &moment.about.processor.layout;
    let has_clock = moment.about.processor.highest.is_some();
    let mut number = 0;
    let mut core = |core: &crate::engine::processor::Core| {
        // The clock of a core that rests means nothing. An empty place would look like a mistake.
        let clock = moment.clocks.get(number).copied().flatten();
        let clock = has_clock.then(|| clock.map_or("idle".into(), words::gigahertz));
        let heat = moment.heat.cores.get(number).copied().flatten();
        number += 1;
        let threads = core.threads.iter().filter_map(|thread| record.threads.get(*thread).cloned()).collect();
        let words = clock.into_iter().chain(heat.map(degrees)).collect::<Vec<_>>().join("  ");
        Core { threads, words, is_hot: heat.is_some_and(|heat| heat >= hot) }
    };
    let parts = layout.parts.iter().zip(names(&layout.parts)).enumerate();
    let mut sets: Vec<Set> = parts
        .map(|(at, (part, name))| {
            let heat = moment.heat.parts.get(at).copied().flatten();
            let is_hot = heat.is_some_and(|heat| heat >= hot);
            Set { name, heat, is_hot, cores: part.cores.iter().map(&mut core).collect() }
        })
        .collect();
    if sets.is_empty() {
        // Some virtual machines do not tell how they are built.
        let one = |course: &super::record::Course| Core { threads: vec![course.clone()], ..Core::default() };
        let name = crate::ui::words::count(record.threads.len(), "thread");
        sets.push(Set { name, cores: record.threads.iter().map(one).collect(), ..Set::default() });
    }
    sets
}

/// "12 cores, 24 threads, 4.7 to 5.6 GHz, 64 MB cache"
fn sentence(about: &About) -> String {
    let count = crate::ui::words::count;
    let (cores, threads) = (about.layout.cores().count(), about.layout.threads());
    let cache: u64 = about.layout.parts.iter().map(|part| part.cache).sum();
    let speed = match (about.base, about.highest) {
        (Some(base), Some(highest)) => Some(format!("{:.1} to {}", base / 1e9, words::gigahertz(highest))),
        (_, highest) => highest.map(|highest| format!("up to {}", words::gigahertz(highest))),
    };
    let facts = [
        (cores > 0).then(|| count(cores, "core")),
        (threads > cores).then(|| count(threads, "thread")),
        speed,
        (cache > 0).then(|| format!("{} MB cache", cache >> 20)),
    ];
    facts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::processor::{self, Kind, Layout, Part};

    #[test]
    fn a_processor_is_described_in_one_line() {
        assert_eq!(sentence(&About::default()), "");
        let part = Part { kind: Kind::Chiplet, cores: vec![processor::Core::default(); 6], cache: 32 << 20 };
        let about = About {
            layout: Layout { parts: vec![part.clone(), part] },
            base: Some(4.7e9),
            highest: Some(5.6e9),
            ..About::default()
        };
        assert_eq!(sentence(&about), "12 cores, 4.7 to 5.6 GHz, 64 MB cache");
    }

    #[test]
    fn without_a_plan_of_the_processor_there_are_still_its_threads() {
        let mut record = Record::default();
        let moment = Moment { is_exact: true, threads: vec![0.5; 4], ..Moment::default() };
        record.add(moment.clone(), std::time::Instant::now());
        let sets = sets(&moment, &record, 90.0);
        assert_eq!((sets.len(), sets[0].cores.len(), sets[0].name.as_str()), (1, 4, "4 threads"));
        assert_eq!(sets[0].cores[3].threads[0].now(), Some(0.5));
    }

    #[test]
    fn a_core_that_rests_says_so() {
        let mut core = processor::Core::default();
        core.threads = vec![0];
        let cores = vec![core; 2];
        let layout = Layout { parts: vec![Part { kind: Kind::Whole, cores, cache: 0 }] };
        let words = |highest| {
            let processor = About { layout: layout.clone(), highest, ..About::default() };
            let about = crate::engine::performance::About { processor, ..Default::default() };
            let moment = Moment { about: about.into(), clocks: vec![Some(5.1e9), None], ..Moment::default() };
            let cores = sets(&moment, &Record::default(), 90.0).remove(0).cores;
            cores.into_iter().map(|core| core.words).collect::<Vec<_>>()
        };
        assert_eq!(words(Some(5.6e9)), ["5.1 GHz", "idle"]);
        assert_eq!(words(None), ["", ""]);
    }
}
