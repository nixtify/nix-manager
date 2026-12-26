//! How rows come and go: one after another, from a small distance and with more and more light. Nothing in here knows a
//! clock, whoever asks says what time it is.

use std::{
    cell::Cell,
    time::{Duration, Instant},
};

use super::{super::motion::Spring, flow::spread};

/// The last one of those that wait comes in after this time at the latest.
const LATEST: Duration = Duration::from_millis(900);
/// No pause is like the one before, or it would beat like a clock. The longest is longer by this part.
const SWING: f64 = 0.5;
/// How a row flies in: from so far below, and how soft the spring is that brings it.
pub const DOWN: f64 = 16.0;
const PULL: f64 = 190.0;
const BOUNCE: f64 = 0.2;
/// What is this close to its place stands there, as a part of the way. That is less than half a pixel.
const NEAR: f64 = 0.02;
/// How it leaves: in this time, and so far up.
const LEAVES: f64 = 0.18;
const UP: f64 = 10.0;

/// The rhythm in which rows come in. It gets faster when many of them wait.
#[derive(Debug)]
pub struct Turns {
    least: Duration,
    last: Option<Instant>,
    /// How many have come so far.
    count: usize,
}

impl Turns {
    /// With the shortest pause for the case that nobody has to hurry.
    pub fn new(least: Duration) -> Self {
        Self { least, last: None, count: 0 }
    }

    fn pause(&self) -> Duration {
        self.least.mul_f64(1.0 + SWING * spread(self.count))
    }

    fn next(&self, now: Instant) -> Instant {
        self.last.map_or(now, |last| now.max(last + self.pause()))
    }

    /// The moments at which so many new ones come in.
    pub fn give(&mut self, count: usize, now: Instant) -> impl Iterator<Item = Instant> + use<> {
        // Those that wait already may take nearly all of the time.
        let next = self.next(now).min(now + LATEST);
        self.count += count;
        let count = count as u32;
        let pause = self.pause().min(LATEST.saturating_sub(next - now) / count.max(1));
        if count > 0 {
            self.last = Some(next + pause * (count - 1));
        }
        (0..count).map(move |at| next + pause * at)
    }

    /// How many can still come in without any hurry.
    pub fn room(&self, now: Instant) -> usize {
        let left = LATEST.saturating_sub(self.next(now) - now);
        left.div_duration_f64(self.pause()).ceil() as usize
    }
}

/// The way of a row to its place.
#[derive(Default)]
pub struct Entrance {
    /// Seconds until it begins.
    waits: Cell<f64>,
    way: Spring,
    light: Cell<f64>,
}

impl Entrance {
    /// One that begins after so many seconds.
    pub fn after(seconds: f64) -> Self {
        Self { waits: Cell::new(seconds), ..Self::default() }
    }

    pub fn end(&self) {
        self.waits.set(0.0);
        self.way.jump(1.0);
        self.light.set(1.0);
    }

    pub fn is_over(&self) -> bool {
        self.way.at() == 1.0 && self.light.get() == 1.0
    }

    /// How far it still is from its place, as a part of the whole way.
    pub fn away(&self) -> f64 {
        1.0 - self.way.at()
    }

    /// Never less than before, although the spring swings.
    pub fn light(&self) -> f64 {
        self.light.get()
    }

    /// Moves on by some seconds, and says whether it still moves.
    pub fn step(&self, seconds: f64) -> bool {
        if self.is_over() {
            return false;
        }
        let late = seconds - self.waits.get();
        self.waits.set((-late).max(0.0));
        if late > 0.0 {
            self.way.step(1.0, late, PULL, BOUNCE);
            self.light.set(self.way.at().clamp(self.light.get(), 1.0));
            if self.way.is_near(1.0, NEAR) {
                self.end();
            }
        }
        !self.is_over()
    }
}

/// The way out.
#[derive(Default)]
pub struct Exit(Cell<f64>);

impl Exit {
    /// Moves on by some seconds, and says whether there is still something of it.
    pub fn step(&self, seconds: f64) -> bool {
        self.0.set((self.0.get() + seconds / LEAVES).min(1.0));
        self.0.get() < 1.0
    }

    /// How far it is above its place.
    pub fn up(&self) -> f64 {
        UP * self.0.get()
    }

    pub fn light(&self) -> f64 {
        1.0 - self.0.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAUSE: Duration = Duration::from_millis(60);

    fn millis(moments: impl Iterator<Item = Instant>, start: Instant) -> Vec<u128> {
        moments.map(|moment| (moment - start).as_millis()).collect()
    }

    #[test]
    fn rows_come_one_after_another() {
        let start = Instant::now();
        let mut turns = Turns::new(PAUSE);
        let mut moments = millis(turns.give(3, start), start);
        // Whoever comes later stands at the end.
        for _ in 0..4 {
            moments.extend(millis(turns.give(1, start + PAUSE), start));
        }
        let pauses: Vec<u128> = moments.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(pauses.iter().all(|pause| (60..=90).contains(pause)), "{pauses:?}");
        assert!(pauses[2..].windows(2).all(|pair| pair[0] != pair[1]), "{pauses:?}");
        let later = start + Duration::from_secs(9);
        assert_eq!(millis(turns.give(1, later), later), [0]);
    }

    #[test]
    fn nobody_waits_for_long() {
        let start = Instant::now();
        let mut turns = Turns::new(PAUSE);
        let moments = millis(turns.give(500, start), start);
        assert!(moments.is_sorted() && moments.last().is_some_and(|last| *last <= 900), "{moments:?}");
        // The same if there is no end to it.
        let mut turns = Turns::new(PAUSE);
        for beat in 0..200 {
            let now = start + Duration::from_millis(80) * beat;
            assert!(turns.give(9, now).all(|moment| moment - now <= LATEST));
        }
    }

    #[test]
    fn there_is_only_so_much_room() {
        let start = Instant::now();
        let mut turns = Turns::new(Duration::from_millis(300));
        assert_eq!(turns.room(start), 3);
        let _ = turns.give(3, start);
        assert_eq!(turns.room(start), 0);
        assert_eq!(turns.room(start + Duration::from_millis(450)), 1);
        assert!(turns.room(start + Duration::from_secs(2)) >= 2);
    }

    #[test]
    fn what_comes_never_gets_darker_and_ends_in_its_place() {
        for pictures in [60.0, 144.0] {
            let entrance = Entrance::after(0.1);
            assert!(entrance.step(0.09) && entrance.away() == 1.0 && entrance.light() == 0.0);
            let (mut before, mut lowest, mut passed) = (0.0, 0.0_f64, 0.0);
            while entrance.step(1.0 / pictures) {
                assert!(entrance.light() >= before);
                (before, passed) = (entrance.light(), passed + 1.0 / pictures);
                lowest = lowest.min(entrance.away());
            }
            assert!((entrance.away(), entrance.light()) == (0.0, 1.0) && passed < 1.0);
            // It swings, but by less than a pixel or two.
            assert!(lowest < 0.0 && lowest * DOWN > -1.0, "{lowest}");
        }
    }

    #[test]
    fn what_leaves_is_gone_soon() {
        let exit = Exit::default();
        assert!(exit.step(LEAVES / 2.0) && exit.light() == 0.5 && exit.up() == UP / 2.0);
        assert!(!exit.step(LEAVES) && exit.light() == 0.0);
    }
}
