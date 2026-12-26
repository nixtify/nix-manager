//! Numbers that run, and words that change now and then. Nothing in here knows a clock: whoever asks says how much time
//! has passed, so a monitor with 60 pictures in a second shows the same as one with 144.

use std::{
    cell::Cell,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

/// How hard a number is pulled to its goal. After half a second hardly anything is missing.
const PULL: f64 = 11.0;
/// Words that change more often than this cannot be read. Everything adds a part of the second one for itself, so that
/// they never change all at once.
const CALM: (f64, f64) = (0.85, 0.6);

/// A number that runs after another one. It begins and ends softly, never runs past it, and ends exactly there.
#[derive(Debug)]
pub struct Flow {
    at: Cell<f64>,
    speed: Cell<f64>,
    goal: Cell<f64>,
    /// What is closer than this is there.
    grain: f64,
}

impl Flow {
    pub fn new(grain: f64) -> Self {
        Self { at: Cell::default(), speed: Cell::default(), goal: Cell::default(), grain }
    }

    pub fn at(&self) -> f64 {
        self.at.get()
    }

    pub fn aim(&self, goal: f64) {
        self.goal.set(goal);
        // It turns around at once if the goal is behind it.
        if self.speed.get() * (goal - self.at.get()) < 0.0 {
            self.speed.set(0.0);
        }
    }

    pub fn jump(&self, to: f64) {
        self.goal.set(to);
        self.arrive();
    }

    /// Ends at once where it was going to.
    pub fn arrive(&self) {
        self.at.set(self.goal.get());
        self.speed.set(0.0);
    }

    /// Moves on by some seconds, and says whether it still moves.
    pub fn step(&self, seconds: f64) -> bool {
        let away = self.at.get() - self.goal.get();
        // A spring that is just strong enough not to swing, as a formula and not in small steps.
        let push = self.speed.get() + PULL * away;
        let fades = (-PULL * seconds).exp();
        let next = (away + push * seconds) * fades;
        if next.abs() < self.grain || next * away < 0.0 {
            self.arrive();
            return false;
        }
        self.at.set(self.goal.get() + next);
        self.speed.set((self.speed.get() - PULL * push * seconds) * fades);
        true
    }
}

/// A part of one for each number, far away from that of its neighbours.
pub fn spread(number: usize) -> f64 {
    (number as f64 * 0.618_034).fract()
}

/// Says when words may change again.
#[derive(Debug)]
pub struct Calm {
    last: Cell<Option<Instant>>,
    pause: Duration,
}

impl Default for Calm {
    fn default() -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        Self::numbered(COUNT.fetch_add(1, Ordering::Relaxed))
    }
}

impl Calm {
    fn numbered(number: usize) -> Self {
        Self { last: Cell::default(), pause: Duration::from_secs_f64(CALM.0 + CALM.1 * spread(number)) }
    }

    /// The next words do not have to wait.
    pub fn hurry(&self) {
        self.last.set(None);
    }

    /// Whether it is time again. If so, the next pause begins.
    pub fn is_due(&self, now: Instant) -> bool {
        let is_due = self.last.get().is_none_or(|last| now.saturating_duration_since(last) >= self.pause);
        if is_due {
            self.last.set(Some(now));
        }
        is_due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs to a goal in so many pictures for each second, and returns all of them.
    fn run(goal: f64, pictures: u32, seconds: u32) -> Vec<f64> {
        let flow = Flow::new(0.5);
        flow.aim(goal);
        let step = |_| {
            flow.step(1.0 / f64::from(pictures));
            flow.at()
        };
        (0..pictures * seconds).map(step).collect()
    }

    #[test]
    fn a_number_arrives_exactly_and_never_runs_past() {
        let way = run(4118.0, 60, 2);
        assert!(way.windows(2).all(|pair| pair[0] <= pair[1]));
        assert_eq!(way.last(), Some(&4118.0));
        // Half a second is enough for nearly all of it, but nothing happens at once.
        assert!(way[2] < 600.0 && way[30] > 3900.0 && way[30] < 4118.0, "{} {}", way[2], way[30]);
    }

    #[test]
    fn every_monitor_shows_the_same() {
        for seconds in [0.1, 0.25, 0.5] {
            let at = |pictures: u32| run(1000.0, pictures, 1)[(f64::from(pictures) * seconds) as usize - 1];
            assert!((at(60) - at(240)).abs() < 1e-6, "{seconds}");
        }
        assert_eq!(run(1000.0, 60, 1).last(), run(1000.0, 144, 1).last());
    }

    #[test]
    fn a_goal_that_moves_is_followed_without_a_jolt() {
        let flow = Flow::new(0.5);
        let mut way = Vec::new();
        for picture in 0..600 {
            // The source only knows more every twelfth picture.
            flow.aim(f64::from(picture / 12) * 40.0);
            flow.step(1.0 / 144.0);
            way.push(flow.at());
        }
        let steps: Vec<f64> = way.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(steps.iter().all(|step| (0.0..6.0).contains(step)));
        assert!(steps[300..].iter().all(|step| *step > 1.0), "it never stands still in between");
    }

    #[test]
    fn a_number_goes_back_only_with_its_source() {
        let flow = Flow::new(0.5);
        flow.aim(100.0);
        for _ in 0..10 {
            flow.step(0.02);
        }
        let before = flow.at();
        flow.aim(20.0);
        while flow.step(0.02) {
            assert!(flow.at() < before && flow.at() > 20.0);
        }
        assert_eq!(flow.at(), 20.0);
    }

    #[test]
    fn words_change_each_at_their_own_time() {
        let start = Instant::now();
        let words: Vec<Calm> = (0..5).map(Calm::numbered).collect();
        assert!(words.iter().all(|calm| calm.is_due(start)));
        let mut changes = Vec::new();
        for beat in 1..=20 {
            let now = start + Duration::from_millis(80) * beat;
            changes.push(words.iter().filter(|calm| calm.is_due(now)).count());
        }
        assert_eq!(changes[..10].iter().sum::<usize>(), 0);
        assert!(changes.iter().all(|count| *count <= 1), "{changes:?}");
    }
}
