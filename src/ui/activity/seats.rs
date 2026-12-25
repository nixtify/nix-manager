//! Which package has which row while a job loads and builds. A package keeps its row until it is done and somebody could
//! see that. Only then another one takes it.

use std::time::{Duration, Instant};

use crate::engine::live::{Item, ItemKind, ItemState};

/// What is over in a blink is only counted. A row would be gone before anybody has read it.
const BLINK: Duration = Duration::from_millis(220);
/// How long it can be seen that a package is done.
const RESTS: Duration = Duration::from_millis(1200);
/// Rows that are free at once are taken one after another.
const TURN: Duration = Duration::from_millis(70);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seat {
    /// The number of the package.
    pub item: usize,
    pub since: Instant,
    /// When somebody first saw that it is done.
    ended: Option<Instant>,
}

#[derive(Debug, Default)]
pub struct Seats {
    seats: Vec<Option<Seat>>,
    taken: Option<Instant>,
}

impl Seats {
    pub fn resize(&mut self, count: usize) {
        self.seats.resize(count, None);
    }

    /// How many rows somebody has. They are taken from the top.
    pub fn taken(&self) -> usize {
        self.seats.iter().flatten().count()
    }

    pub fn get(&self, row: usize) -> Option<Seat> {
        self.seats.get(row).copied().flatten()
    }

    /// Notes what is done by now. This is asked for together with the counters, so that both say the same.
    pub fn count(&mut self, items: &[Item], now: Instant) {
        for seat in self.seats.iter_mut().flatten() {
            if items.get(seat.item).is_none_or(|item| item.state != ItemState::Active) {
                seat.ended.get_or_insert(now);
            }
        }
    }

    /// Whether its row says that it is done.
    pub fn is_over(&self, row: usize) -> bool {
        self.get(row).is_some_and(|seat| seat.ended.is_some())
    }

    /// Gives one free row to the package that will need it the longest.
    pub fn fill(&mut self, items: &[Item], now: Instant) {
        if self.taken.is_some_and(|taken| now - taken < TURN) {
            return;
        }
        let is_free = |seat: &Option<Seat>| {
            seat.is_none_or(|seat| seat.ended.is_some_and(|ended| now - ended >= RESTS))
        };
        // A row that nobody had is better than one where something can still be read.
        let empty = self.seats.iter().position(Option::is_none);
        let Some(row) = empty.or_else(|| self.seats.iter().position(is_free)) else { return };
        if let Some(item) = self.next(items, now) {
            self.seats[row] = Some(Seat { item, since: now, ended: None });
            self.taken = Some(now);
        }
    }

    fn next(&self, items: &[Item], now: Instant) -> Option<usize> {
        let waits =
            self.waiting(items).filter(|(_, item)| item.since.is_none_or(|since| now - since >= BLINK));
        waits.max_by_key(|(_, item)| (item.kind == ItemKind::Build, item.weight())).map(|(at, _)| at)
    }

    /// Packages that are worked on and have no row.
    fn waiting<'a>(&self, items: &'a [Item]) -> impl Iterator<Item = (usize, &'a Item)> {
        let taken: Vec<usize> = self.seats.iter().flatten().map(|seat| seat.item).collect();
        let active = items.iter().enumerate().filter(|(_, item)| item.state == ItemState::Active);
        active.filter(move |(at, _)| !taken.contains(at))
    }

    /// How many of them there are, once every row is taken.
    pub fn left_over(&self, items: &[Item]) -> usize {
        if self.seats.iter().any(Option::is_none) { 0 } else { self.waiting(items).count() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active(kind: ItemKind, size: u64, since: Instant) -> Item {
        Item { kind, size, state: ItemState::Active, since: Some(since), ..Item::default() }
    }

    fn rows(seats: &Seats) -> Vec<Option<usize>> {
        (0..seats.seats.len()).map(|row| seats.get(row).map(|seat| seat.item)).collect()
    }

    #[test]
    fn builds_come_first_and_then_the_largest() {
        let start = Instant::now();
        let after = |millis: u64| start + Duration::from_millis(millis);
        let mut items = vec![
            active(ItemKind::Download, 5, start),
            active(ItemKind::Download, 90, start),
            active(ItemKind::Build, 0, start),
            active(ItemKind::Download, 500, after(300)),
        ];
        let mut seats = Seats::default();
        seats.resize(2);
        seats.fill(&items, after(100));
        assert_eq!(rows(&seats), [None, None]);
        for millis in [300, 310, 400, 500] {
            seats.fill(&items, after(millis));
        }
        assert_eq!((rows(&seats), seats.left_over(&items)), (vec![Some(2), Some(1)], 2));

        // It is done, and that can be read for a while.
        items[1].state = ItemState::Done;
        seats.fill(&items, after(9000));
        assert_eq!((rows(&seats)[1], seats.is_over(1)), (Some(1), false));
        seats.count(&items, after(9000));
        seats.fill(&items, after(10_100));
        assert_eq!((rows(&seats)[1], seats.is_over(1)), (Some(1), true));
        seats.fill(&items, after(10_200));
        assert_eq!((rows(&seats)[1], seats.is_over(1)), (Some(3), false));
    }

    #[test]
    fn fewer_rows_keep_the_first_ones() {
        let start = Instant::now();
        let items = vec![active(ItemKind::Download, 5, start); 3];
        let mut seats = Seats::default();
        seats.resize(3);
        for turn in 5..9 {
            seats.fill(&items, start + TURN * turn);
        }
        assert_eq!(seats.left_over(&items), 0);
        let before = rows(&seats);
        seats.resize(1);
        assert_eq!((rows(&seats), seats.left_over(&items)), (before[..1].to_vec(), 2));
    }
}
