//! Drawings made of blocks: how full something is, as a grid or as one row, and the processes of a program side by side.

use std::cell::{Cell, RefCell};

use super::picture::{Brush, Drawing, Steps, whole};
use crate::ui::words;

/// How wide and tall a block is with its gap, and the gaps.
const BLOCK: ((f32, f32), (f32, f32)) = ((11.0, 16.0), (3.0, 4.0));
const ROWS: usize = 6;
/// How tall all of its rows are.
pub const FULL: f32 = ROWS as f32 * BLOCK.0.1;
/// Fewer blocks than this say nothing.
const FEW: usize = 3;

/// How full a memory is.
#[derive(Clone, Default, PartialEq)]
pub struct Full {
    pub all: u64,
    pub used: u64,
    /// Copies of files, which make room when somebody needs it.
    pub cache: u64,
    /// The part of the program that the page is about right now.
    pub own: Option<(String, u64)>,
    /// Whether somebody has chosen that program.
    pub is_chosen: bool,
}

/// Every block is an equal part of the memory.
#[derive(Default)]
pub struct Cells(RefCell<Full>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Own,
    Used,
    Cache,
    Free,
}

struct Grid {
    columns: Steps,
    rows: usize,
    top: f64,
}

impl Grid {
    fn new((width, height): (f64, f64)) -> Self {
        let ((wide, tall), (gap, below)) = BLOCK;
        let rows = (((height + whole(below)) / whole(tall)).floor() as usize).clamp(1, ROWS);
        let used = rows as f64 * whole(tall) - whole(below);
        let top = ((height - used) / 2.0).floor().max(0.0);
        Self { columns: Steps::fitting((0.0, width), whole(wide), whole(gap)), rows, top }
    }

    fn count(&self) -> usize {
        self.columns.count * self.rows
    }

    fn place(&self, at: usize) -> (f64, f64, f64, f64) {
        let ((_, tall), (_, below)) = BLOCK;
        let (x, wide) = self.columns.part(at % self.columns.count);
        let y = self.top + (at / self.columns.count) as f64 * whole(tall);
        (x, y, wide, whole(tall) - whole(below))
    }

    fn at(&self, (x, y): (f64, f64)) -> Option<usize> {
        let row = ((y - self.top) / whole(BLOCK.0.1)).floor();
        let row = (row >= 0.0 && row < self.rows as f64).then_some(row as usize)?;
        Some(row * self.columns.count + self.columns.at(x)?)
    }
}

impl Full {
    /// What a block shows, and which part of it, from 0 to 1.
    fn state(&self, at: usize, count: usize) -> (State, f64) {
        let each = self.all.max(1) as f64 / count as f64;
        let (own, used) = (self.own.as_ref().map_or(0, |own| own.1.min(self.used)), self.used);
        let filled = |bytes: u64| bytes as f64 / each - at as f64;
        // What has only a little of it in the last block still has that block.
        if filled(own) > 0.5 || at == 0 && own > 0 {
            (State::Own, 1.0)
        } else if filled(used) > 0.0 {
            (State::Used, filled(used).min(1.0))
        } else if filled(used + self.cache) > 0.0 {
            (State::Cache, 1.0)
        } else {
            (State::Free, 1.0)
        }
    }
}

impl Cells {
    pub fn set(&self, full: Full) {
        self.0.replace(full);
    }
}

impl Drawing for Cells {
    fn draw(&self, brush: &Brush, at: Option<(f64, f64)>) {
        let full = self.0.borrow();
        let palette = &brush.palette;
        let grid = Grid::new((brush.width, brush.height));
        let pointed = at.and_then(|at| grid.at(at)).map(|at| full.state(at, grid.count()).0);
        for at in 0..grid.count() {
            let (state, part) = full.state(at, grid.count());
            let place = grid.place(at);
            let is_lit = pointed == Some(state);
            let light = |light: f64| {
                if is_lit {
                    1.0
                } else if pointed.is_some() {
                    light * 0.5
                } else {
                    light
                }
            };
            match state {
                State::Own => brush.block(
                    place,
                    brush.tone(palette.primary, light(if full.is_chosen { 1.0 } else { 0.72 })),
                ),
                State::Used => {
                    brush.block(place, brush.tone(palette.primary, light(0.36) * (0.3 + 0.7 * part)))
                }
                State::Cache => {
                    brush.hollow(place, if is_lit { palette.on_surface_variant } else { palette.outline });
                }
                State::Free if is_lit => brush.block(place, palette.surface_highest),
                State::Free => brush.block(place, brush.empty()),
            }
        }
    }

    fn say(&self, size: (f64, f64), at: (f64, f64)) -> Option<String> {
        let full = self.0.borrow();
        let grid = Grid::new(size);
        let own = full.own.as_ref();
        let left = full.all.saturating_sub(full.used + full.cache);
        Some(match full.state(grid.at(at)?, grid.count()).0 {
            State::Own => own.map(|(name, bytes)| format!("{name} {}", words::memory(*bytes)))?,
            State::Used => {
                let others = full.used - own.map_or(0, |own| own.1.min(full.used));
                format!("{} {}", if own.is_some() { "others" } else { "used" }, words::memory(others))
            }
            State::Cache => format!("cache, free when needed {}", words::memory(full.cache)),
            State::Free => format!("free {}", words::memory(left)),
        })
    }
}

/// One row of blocks. The last one that is filled can be filled in part.
pub struct Meter {
    /// How much of the row is filled, from 0 to 1, and how bright.
    shows: Cell<(f64, f64)>,
    /// How many blocks there are. In a list, where there are many of these, the empty ones are left out. Without a
    /// number, there are as many as there is room for, and all of them are seen.
    count: Option<usize>,
}

impl Meter {
    pub fn new(count: Option<usize>) -> Self {
        Self { shows: Cell::default(), count }
    }

    /// Says whether somebody would see a difference.
    pub fn set(&self, part: f64, light: f64) -> bool {
        // Ten steps in every block are more than an eye can tell apart.
        let steps = self.count.unwrap_or(40) as f64 * 10.0;
        let shows = ((part.clamp(0.0, 1.0) * steps).ceil() / steps, light);
        self.shows.replace(shows) != shows
    }
}

impl Drawing for Meter {
    fn draw(&self, brush: &Brush, _: Option<(f64, f64)>) {
        let (part, light) = self.shows.get();
        let ((wide, _), (gap, _)) = BLOCK;
        let steps = match self.count {
            Some(count) => Steps::shared((0.0, brush.width), count),
            None => Steps::fitting((0.0, brush.width), whole(wide), whole(gap)),
        };
        if steps.count < FEW {
            return;
        }
        for at in 0..steps.count {
            let (x, wide) = steps.part(at);
            let filled = (part * steps.count as f64 - at as f64).clamp(0.0, 1.0);
            let color = if filled > 0.0 {
                brush.tone(brush.palette.primary, light * (0.35 + 0.65 * filled))
            } else if self.count.is_none() {
                brush.empty()
            } else {
                break;
            };
            brush.block((x, 0.0, wide, brush.height), color);
        }
    }
}

/// The processes of a program: one column for each, as tall as its part of the memory.
#[derive(Default)]
pub struct Shares(RefCell<Vec<(String, u64)>>);

/// The widest a column gets, with its gap, and the gap.
const SHARE: (f32, f32) = (17.0, 3.0);

fn columns(count: usize, width: f64) -> Steps {
    let (step, gap) = (whole(SHARE.0), whole(SHARE.1));
    let step = step.min(((width + gap) / count.max(1) as f64).floor()).max(2.0);
    let gap = gap.min(step - 1.0);
    let end = (count as f64 * step - gap).clamp(1.0, width.max(1.0));
    Steps::fitting((0.0, end), step, gap)
}

impl Shares {
    pub fn set(&self, processes: Vec<(String, u64)>) {
        self.0.replace(processes);
    }
}

impl Drawing for Shares {
    fn draw(&self, brush: &Brush, at: Option<(f64, f64)>) {
        let processes = self.0.borrow();
        let most = processes.iter().map(|one| one.1).max().unwrap_or(0).max(1) as f64;
        let steps = columns(processes.len(), brush.width);
        let pointed = at.and_then(|(x, _)| steps.at(x));
        for (at, (_, bytes)) in processes.iter().enumerate().take(steps.count) {
            let (x, wide) = steps.part(at);
            let tall = (*bytes as f64 / most * brush.height).round().max(whole(3.0));
            let light = match pointed {
                Some(pointed) => {
                    if pointed == at {
                        1.0
                    } else {
                        0.3
                    }
                }
                None => 0.45,
            };
            brush.block((x, brush.height - tall, wide, tall), brush.tone(brush.palette.primary, light));
        }
    }

    fn say(&self, (width, _): (f64, f64), (x, _): (f64, f64)) -> Option<String> {
        let processes = self.0.borrow();
        let (name, bytes) = processes.get(columns(processes.len(), width).at(x)?)?;
        Some(format!("{name}, {}", words::memory(*bytes)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_say_what_the_memory_is_for() {
        let full =
            Full { all: 100, used: 45, cache: 30, own: Some(("firefox".into(), 12)), is_chosen: false };
        let states: Vec<State> = (0..10).map(|at| full.state(at, 10).0).collect();
        let count = |state| states.iter().filter(|one| **one == state).count();
        assert_eq!([State::Own, State::Used, State::Cache, State::Free].map(count), [1, 4, 3, 2]);
        assert!(full.state(4, 10) == (State::Used, 0.5));
        // Even the smallest program can be found.
        let small = Full { own: Some(("fish".into(), 1)), ..full };
        assert!(small.state(0, 10).0 == State::Own && small.state(1, 10).0 == State::Used);
        assert!(Full::default().state(0, 10).0 == State::Free);
    }

    #[test]
    fn a_row_changes_only_where_somebody_can_see_it() {
        let meter = Meter::new(Some(10));
        assert!(meter.set(0.5, 1.0) && !meter.set(0.4999, 1.0));
        assert!(meter.set(0.52, 1.0) && meter.set(0.52, 0.5));
    }

    #[test]
    fn many_processes_get_thin_columns() {
        assert_eq!(columns(3, 300.0).count, 3);
        assert_eq!(columns(60, 300.0).count, 60);
    }
}
