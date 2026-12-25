//! The processor from the inside: what each of its threads does now, and what they did over the last minutes. Cores that
//! belong together stand together.

use std::cell::RefCell;

use super::{
    columns::{ground, when},
    picture::{Brush, Drawing, Side, Steps, TEXT, whole},
    record::Course,
};
use crate::{
    engine::processor::{Kind, Part},
    ui::words,
};

/// One group of cores.
#[derive(Clone, Default)]
pub struct Set {
    /// "chiplet 1"
    pub name: String,
    /// Only chiplets of AMD have a sensor of their own.
    pub heat: Option<f64>,
    pub is_hot: bool,
    pub cores: Vec<Core>,
}

#[derive(Clone, Default)]
pub struct Core {
    pub threads: Vec<Course>,
    /// "5.1 GHz", and what else there is to know about it right now.
    pub words: String,
    pub is_hot: bool,
}

/// What to call the parts of a processor. Two of a kind get a number.
pub fn names(parts: &[Part]) -> Vec<String> {
    let name = |(at, part): (usize, &Part)| {
        let one = match part.kind {
            Kind::Whole => {
                return words::count(part.cores.iter().map(|core| core.threads.len()).sum(), "thread");
            }
            Kind::Chiplet => "chiplet",
            Kind::Cluster => "cluster",
            Kind::Fast => "fast cores",
            Kind::Small => "small cores",
        };
        let is_it = |other: &&Part| other.kind == part.kind;
        if parts.iter().filter(is_it).count() < 2 {
            return one.to_string();
        }
        format!("{one} {}", parts[..at].iter().filter(is_it).count() + 1)
    };
    parts.iter().enumerate().map(name).collect()
}

/// Every thread as a column that is as tall as it is busy.
#[derive(Default)]
pub struct Threads(RefCell<(Vec<Set>, bool)>);

/// The distances between groups, between cores, and between the threads of a core, with enough room and without.
const APART: [(f32, f32, f32); 2] = [(20.0, 5.0, 2.5), (12.0, 2.0, 1.0)];

/// Where a thread is: its group, its core among all cores, and the left edge of its column.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    set: usize,
    core: usize,
    x: f64,
}

/// Where all threads are, and how wide each column is. `sets` has the number of threads of each core.
fn spots(sets: &[Vec<usize>], width: f64) -> (Vec<Spot>, f64) {
    let cores: usize = sets.iter().map(Vec::len).sum();
    let threads: usize = sets.iter().flatten().sum();
    let column = |(group, core, twin): (f32, f32, f32)| {
        let gaps = sets.len().saturating_sub(1) as f64 * whole(group)
            + cores.saturating_sub(sets.len()) as f64 * whole(core)
            + threads.saturating_sub(cores) as f64 * whole(twin);
        (width - gaps) / threads.max(1) as f64
    };
    let apart = APART.into_iter().find(|apart| column(*apart) >= whole(4.0)).unwrap_or(APART[1]);
    let (wide, (group, gap, twin)) = (column(apart).max(1.0), apart);
    let (mut spots, mut x, mut number) = (Vec::with_capacity(threads), 0.0, 0);
    for (set, cores) in sets.iter().enumerate() {
        for (at, threads) in cores.iter().enumerate() {
            for thread in 0..*threads {
                spots.push(Spot { set, core: number, x });
                x += wide + if thread + 1 < *threads { whole(twin) } else { 0.0 };
            }
            number += 1;
            x += if at + 1 < cores.len() { whole(gap) } else { 0.0 };
        }
        x += whole(group);
    }
    (spots, wide)
}

fn shape(sets: &[Set]) -> Vec<Vec<usize>> {
    sets.iter().map(|set| set.cores.iter().map(|core| core.threads.len()).collect()).collect()
}

fn threads(sets: &[Set]) -> impl Iterator<Item = &Course> {
    sets.iter().flat_map(|set| &set.cores).flat_map(|core| &core.threads)
}

impl Threads {
    pub fn set(&self, sets: &[Set], is_bright: bool) {
        self.0.replace((sets.to_vec(), is_bright));
    }
}

/// The column that is here, or left of here.
fn pointed(spots: &[Spot], x: f64) -> Option<usize> {
    spots.iter().rposition(|spot| spot.x <= x)
}

impl Drawing for Threads {
    fn draw(&self, brush: &Brush, at: Option<(f64, f64)>) {
        let (sets, is_bright) = &*self.0.borrow();
        let palette = &brush.palette;
        let (spots, wide) = spots(&shape(sets), brush.width);
        let letter = whole(TEXT);
        let (top, ground) = ((letter / 2.0).round(), ground(brush));
        let pointed = at.and_then(|(x, _)| pointed(&spots, x));
        for (at, (spot, course)) in spots.iter().zip(threads(sets)).enumerate() {
            let (x, end) = (spot.x.round(), (spot.x + wide).round());
            let place = |tall: f64| (x, ground - tall, (end - x).max(1.0), tall);
            brush.block(place(ground - top), brush.empty());
            let Some(busy) = course.now() else { continue };
            let light = match pointed {
                Some(pointed) if pointed == at => 1.0,
                Some(_) => 0.3,
                None => (0.4 + 0.6 * busy) * if *is_bright { 1.0 } else { 0.75 },
            };
            let tall = (busy * (ground - top)).round().max(whole(3.0));
            brush.block(place(tall), brush.tone(palette.primary, light));
        }
        // The name of each group is in the middle of a line below it.
        let y = brush.height - letter / 2.0;
        for (at, set) in sets.iter().enumerate() {
            let mut own = spots.iter().filter(|spot| spot.set == at);
            let Some(first) = own.next() else { continue };
            let (start, end) = (first.x, own.next_back().map_or(first.x, |last| last.x) + wide);
            let ((text, _), middle) = (brush.size(&set.name), ((start + end) / 2.0).round());
            let gap = text / 2.0 + whole(8.0);
            if text < end - start {
                brush.text(&set.name, Side::Around, (middle, y), palette.on_surface_variant);
                brush.line((start, middle - gap), y, palette.outline);
                brush.line((middle + gap, end), y, palette.outline);
            }
        }
    }

    fn say(&self, (width, _): (f64, f64), (x, _): (f64, f64)) -> Option<String> {
        let (sets, _) = &*self.0.borrow();
        let (spots, _) = spots(&shape(sets), width);
        let at = pointed(&spots, x)?;
        let busy = threads(sets).nth(at)?.now()?;
        Some(format!("core {}, thread {}: {:.0} %", spots[at].core + 1, at + 1, busy * 100.0))
    }
}

/// Every core over time: a row of small blocks for each of its threads, and what it does now at the end.
#[derive(Default)]
pub struct Roll(RefCell<Vec<Set>>);

/// A block with its gap, and the gap.
const CELL: (f32, f32) = (8.0, 2.0);

/// Where the rows of the roll are. All groups are below each other, each with a line for its name.
struct Rows {
    head: f64,
    /// How tall the row of a thread is, with the gap below it.
    row: f64,
    /// Where each group begins.
    starts: Vec<f64>,
}

impl Rows {
    fn new(sets: &[Set], height: f64) -> Self {
        let head = whole(TEXT + 8.0);
        let threads = threads(sets).count().max(1) as f64;
        let row = ((height - head * sets.len() as f64) / threads).floor().clamp(2.0, whole(24.0));
        let mut top = 0.0;
        let starts = sets
            .iter()
            .map(|set| {
                let start = top;
                let threads: usize = set.cores.iter().map(|core| core.threads.len()).sum();
                top += head + row * threads as f64;
                start
            })
            .collect();
        Self { head, row, starts }
    }

    /// The thread at this height, and its core, both among all of them.
    fn at(&self, sets: &[Set], y: f64) -> Option<(usize, usize)> {
        let set = self.starts.iter().rposition(|start| y >= start + self.head)?;
        let row = ((y - self.starts[set] - self.head) / self.row) as usize;
        let before = &sets[..set];
        let own = sets[set].cores.iter().enumerate();
        let mut own = own.flat_map(|(at, core)| core.threads.iter().map(move |_| at));
        let core = own.nth(row)? + before.iter().map(|set| set.cores.len()).sum::<usize>();
        Some((threads(before).count() + row, core))
    }
}

impl Roll {
    pub fn set(&self, sets: &[Set]) {
        self.0.replace(sets.to_vec());
    }
}

/// The room for the number of a core, and for the words at the end of its row.
fn sides(sets: &[Set]) -> (f64, f64) {
    let words = sets.iter().flat_map(|set| &set.cores).map(|core| core.words.chars().count());
    let longest = words.max().filter(|count| *count > 0);
    (whole(32.0), longest.map_or(0.0, |count| whole(count as f32 * 8.0 + 12.0)))
}

impl Drawing for Roll {
    fn draw(&self, brush: &Brush, at: Option<(f64, f64)>) {
        let sets = &*self.0.borrow();
        let palette = &brush.palette;
        let letter = whole(TEXT);
        let rows = Rows::new(sets, brush.height);
        let (left, right) = sides(sets);
        let steps = Steps::fitting((left, brush.width - right), whole(CELL.0), whole(CELL.1));
        let gap = if rows.row >= whole(8.0) { whole(2.0) } else { 1.0 };
        let pointed = at.and_then(|(x, y)| Some((steps.at(x)?, rows.at(sets, y)?)));
        let (mut number, mut thread) = (0, 0);
        for (set, start) in sets.iter().zip(&rows.starts) {
            let middle = start + letter / 2.0;
            brush.text(&set.name, Side::After, (0.0, middle), palette.on_surface_variant);
            if let Some(heat) = set.heat {
                let color = if set.is_hot { palette.error } else { palette.on_surface };
                brush.text(&format!("{heat:.0} °C"), Side::Before, (brush.width, middle), color);
            }
            let mut y = start + rows.head;
            // Without room for a word at each core, only some of them have one.
            let twins = set.cores.first().map_or(1, |core| core.threads.len()) as f64;
            let every = (letter / (rows.row * twins)).ceil().max(1.0) as usize;
            for (at, core) in set.cores.iter().enumerate() {
                let tall = rows.row * core.threads.len() as f64;
                let is_pointed = pointed.is_some_and(|(_, (_, core))| core == number);
                if at % every == 0 {
                    let middle = y + (tall - gap) / 2.0;
                    let shade = if is_pointed { palette.on_surface } else { palette.on_surface_variant };
                    let (name, end) = (left - whole(10.0), brush.width);
                    brush.text(&(number + 1).to_string(), Side::Before, (name, middle), shade);
                    let shade = if core.is_hot { palette.error } else { shade };
                    brush.text(&core.words, Side::Before, (end, middle), shade);
                }
                for course in &core.threads {
                    for column in 0..steps.count {
                        let (x, wide) = steps.part(column);
                        let place = (x, y, wide, rows.row - gap);
                        let Some(busy) = course.back(steps.count - 1 - column) else {
                            continue;
                        };
                        let is_it = pointed.is_some_and(|(at, (one, _))| (at, one) == (column, thread));
                        // Small differences at the lower end are where most of the time is spent.
                        let light = if is_it { 1.0 } else { 0.08 + 0.92 * busy.powf(0.7) };
                        brush.block(place, brush.tone(palette.primary, light));
                        if is_it {
                            brush.hollow(
                                (x - 1.0, y - 1.0, wide + 2.0, rows.row - gap + 2.0),
                                palette.primary,
                            );
                        }
                    }
                    y += rows.row;
                    thread += 1;
                }
                number += 1;
            }
        }
    }

    fn say(&self, (width, height): (f64, f64), (x, y): (f64, f64)) -> Option<String> {
        let sets = &*self.0.borrow();
        let (left, right) = sides(sets);
        let steps = Steps::fitting((left, width - right), whole(CELL.0), whole(CELL.1));
        let (thread, core) = Rows::new(sets, height).at(sets, y)?;
        let back = steps.count - 1 - steps.at(x)?;
        let busy = threads(sets).nth(thread)?.back(back)?;
        Some(format!("core {}, thread {}: {:.0} %, {}", core + 1, thread + 1, busy * 100.0, when(back)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(name: &str, cores: usize, threads: usize) -> Set {
        let core = Core { threads: vec![Course::default(); threads], ..Core::default() };
        Set { name: name.into(), cores: vec![core; cores], ..Set::default() }
    }

    #[test]
    fn threads_fill_the_width() {
        for sets in [vec![vec![2; 6]; 2], vec![vec![2; 6], vec![1; 8]], vec![vec![1; 4]], vec![vec![2; 32]]] {
            let (spots, wide) = spots(&sets, 400.0);
            assert_eq!(spots.len(), sets.iter().flatten().sum::<usize>());
            assert!((spots.last().unwrap().x + wide - 400.0).abs() < 0.01, "{sets:?}");
        }
        let (spots, _) = spots(&[vec![2, 2], vec![1]], 400.0);
        let places: Vec<_> = spots.iter().map(|spot| (spot.set, spot.core)).collect();
        assert_eq!(places, [(0, 0), (0, 0), (0, 1), (0, 1), (1, 2)]);
        assert_eq!(
            (pointed(&spots, 0.0), pointed(&spots, 399.0), pointed(&spots, -1.0)),
            (Some(0), Some(4), None)
        );
    }

    #[test]
    fn the_roll_knows_what_is_where() {
        let sets = [set("fast cores", 2, 2), set("small cores", 3, 1)];
        let rows = Rows::new(&sets, 2.0 * 26.0 + 70.0);
        assert_eq!((rows.head, rows.row, rows.starts.clone()), (26.0, 10.0, vec![0.0, 66.0]));
        let at = |y: f64| rows.at(&sets, y);
        assert_eq!((at(10.0), at(27.0), at(57.0)), (None, Some((0, 0)), Some((3, 1))));
        // The name of the second group, its first core, and what is below everything.
        assert_eq!((at(70.0), at(95.0), at(121.0), at(130.0)), (None, Some((4, 2)), Some((6, 4)), None));
    }

    #[test]
    fn parts_have_names() {
        let part = |kind| Part { kind, cores: Vec::new(), cache: 0 };
        let names = |kinds: &[Kind]| super::names(&kinds.iter().copied().map(part).collect::<Vec<_>>());
        assert_eq!(names(&[Kind::Chiplet, Kind::Chiplet]), ["chiplet 1", "chiplet 2"]);
        assert_eq!(names(&[Kind::Fast, Kind::Small]), ["fast cores", "small cores"]);
        assert_eq!(names(&[Kind::Whole]), ["0 threads"]);
    }
}
