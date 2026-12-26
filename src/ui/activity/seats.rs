//! Which package has which row while a job loads and builds. A package keeps its row until it is done and somebody could
//! see that. Only then another one takes it.

use std::{
    cmp::Reverse,
    time::{Duration, Instant},
};

use super::arrival::Turns;
use crate::engine::live::{Item, ItemKind, ItemState};

/// What is over in a blink is only counted. A row would be gone before anybody has read it.
const BLINK: Duration = Duration::from_millis(220);
/// The time that a bar has to run to its end before the row says that the package is done.
const FILLS: Duration = Duration::from_millis(350);
/// How long that can be read, and how long if nobody waits for the row.
const RESTS: Duration = Duration::from_millis(1200);
const LINGERS: Duration = Duration::from_millis(2000);
/// Rows that are free at once are taken, and left, one after another.
const TURN: Duration = Duration::from_millis(65);
const LEAVES: Duration = Duration::from_millis(240);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seat {
    /// The number of the package.
    pub item: usize,
    /// When it comes in, which can be in a moment.
    pub since: Instant,
    /// When its row says that it is done.
    ended: Option<Instant>,
}

impl Seat {
    /// Whether its row says that it is done.
    pub fn is_over(&self, now: Instant) -> bool {
        self.has_been_over(Duration::ZERO, now)
    }

    fn has_been_over(&self, time: Duration, now: Instant) -> bool {
        self.ended.is_some_and(|ended| now >= ended + time)
    }
}

#[derive(Debug)]
pub struct Seats {
    seats: Vec<Option<Seat>>,
    turns: Turns,
    /// When the last row was left without another package for it.
    left: Option<Instant>,
}

impl Default for Seats {
    fn default() -> Self {
        Self { seats: Vec::new(), turns: Turns::new(TURN), left: None }
    }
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

    /// Looks who is done, and gives the free rows to those who will need them the longest. The answer is a row that was
    /// left without anybody for it: all below it move up.
    pub fn update(&mut self, items: &[Item], now: Instant) -> Option<usize> {
        for seat in self.seats.iter_mut().flatten() {
            if items.get(seat.item).is_none_or(|item| item.state != ItemState::Active) {
                seat.ended.get_or_insert(now.max(seat.since) + FILLS);
            }
        }
        self.fill(items, now);
        self.leave(items, now)
    }

    fn fill(&mut self, items: &[Item], now: Instant) {
        // A row that nobody had is better than one where something can still be read.
        let mut free: Vec<usize> = (0..self.seats.len()).filter(|row| self.seats[*row].is_none()).collect();
        let has_rested = |row: &usize| self.get(*row).is_some_and(|seat| seat.has_been_over(RESTS, now));
        free.extend((0..self.seats.len()).filter(has_rested));
        if free.is_empty() {
            return;
        }
        let can_be_read = |(_, item): &(usize, &Item)| item.since.is_none_or(|since| now - since >= BLINK);
        let mut next: Vec<(usize, &Item)> = self.waiting(items).filter(can_be_read).collect();
        next.sort_by_key(|(_, item)| Reverse((item.kind == ItemKind::Build, item.weight())));
        next.truncate(free.len());
        let moments = self.turns.give(next.len(), now);
        for ((row, (item, _)), since) in free.into_iter().zip(next).zip(moments) {
            self.seats[row] = Some(Seat { item, since, ended: None });
        }
    }

    /// While others go on, a package that is done does not stay for good.
    fn leave(&mut self, items: &[Item], now: Instant) -> Option<usize> {
        let is_at_work = self.seats.iter().flatten().any(|seat| seat.ended.is_none());
        let waits = self.left.is_some_and(|left| now - left < LEAVES) || self.waiting(items).next().is_some();
        if !is_at_work || waits {
            return None;
        }
        let has_lingered = |seat: &Option<Seat>| seat.is_some_and(|seat| seat.has_been_over(LINGERS, now));
        let row = self.seats.iter().position(has_lingered)?;
        self.seats.remove(row);
        self.seats.push(None);
        self.left = Some(now);
        Some(row)
    }

    /// Packages that are worked on and have no row.
    fn waiting<'a>(&self, items: &'a [Item]) -> impl Iterator<Item = (usize, &'a Item)> + use<'a> {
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
        seats.update(&items, after(100));
        assert_eq!(rows(&seats), [None, None]);
        seats.update(&items, after(300));
        assert_eq!((rows(&seats), seats.left_over(&items)), (vec![Some(2), Some(1)], 2));
        // They do not come in at the same time.
        assert!(seats.get(1).unwrap().since - seats.get(0).unwrap().since >= TURN);

        // It is done, and that can be read for a while.
        items[1].state = ItemState::Done;
        let is_over = |seats: &Seats, now| seats.get(1).is_some_and(|seat| seat.is_over(now));
        seats.update(&items, after(9000));
        assert!(!is_over(&seats, after(9000)) && is_over(&seats, after(9350)));
        seats.update(&items, after(10_500));
        assert_eq!(rows(&seats)[1], Some(1));
        seats.update(&items, after(10_550));
        assert_eq!(rows(&seats)[1], Some(3));
    }

    #[test]
    fn a_row_that_nobody_needs_is_left() {
        let start = Instant::now();
        let after = |millis: u64| start + Duration::from_millis(millis);
        let mut items = vec![active(ItemKind::Download, 5, start); 3];
        let mut seats = Seats::default();
        seats.resize(4);
        assert_eq!(seats.update(&items, after(500)), None);
        (items[0].state, items[1].state) = (ItemState::Done, ItemState::Done);
        assert_eq!(seats.update(&items, after(1000)), None);
        assert_eq!(seats.update(&items, after(3300)), None);
        // One after the other, and the rest moves up.
        assert_eq!(seats.update(&items, after(3400)), Some(0));
        assert_eq!(seats.update(&items, after(3450)), None);
        assert_eq!(seats.update(&items, after(3700)), Some(0));
        assert_eq!(rows(&seats), [Some(2), None, None, None]);
        // The last one stays, or nothing would be left to see.
        items[2].state = ItemState::Done;
        seats.update(&items, after(4000));
        assert_eq!(seats.update(&items, after(9000)), None);
    }

    #[test]
    fn fewer_rows_keep_the_first_ones() {
        let start = Instant::now();
        let items = vec![active(ItemKind::Download, 5, start); 3];
        let mut seats = Seats::default();
        seats.resize(3);
        seats.update(&items, start + BLINK);
        assert_eq!(seats.left_over(&items), 0);
        let before = rows(&seats);
        seats.resize(1);
        assert_eq!((rows(&seats), seats.left_over(&items)), (before[..1].to_vec(), 2));
    }
}
