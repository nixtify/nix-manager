//! How fast something arrived, along its whole amount. Drawn with the amount as the width, nothing in such a picture
//! ever moves to another place, and what is still missing can be seen as well.

use serde::{Deserialize, Serialize};

/// So many marks are kept. After that, every other one goes.
const MOST: usize = 256;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Course {
    /// How much was there after how many seconds. Both only grow.
    marks: Vec<(u64, f32)>,
}

impl Course {
    /// Writes down how much is there by now. While nothing arrives there is nothing to write: the next mark says how
    /// long that took.
    pub fn mark(&mut self, amount: u64, seconds: f64) {
        if self.marks.last().is_some_and(|(before, _)| amount <= *before) {
            return;
        }
        if self.marks.len() == MOST {
            let mut at = 0;
            self.marks.retain(|_| {
                at += 1;
                at % 2 == 1
            });
        }
        self.marks.push((amount, seconds as f32));
    }

    pub fn amount(&self) -> u64 {
        self.marks.last().map_or(0, |mark| mark.0)
    }

    /// Bytes per second from the start until the last of it was there.
    pub fn average(&self) -> Option<f64> {
        self.marks
            .last()
            .filter(|(_, seconds)| *seconds > 0.0)
            .map(|(all, seconds)| *all as f64 / f64::from(*seconds))
    }

    /// Bytes per second between the two marks where it was the fastest.
    pub fn fastest(&self) -> f64 {
        self.marks.windows(2).map(speed).fold(0.0, f64::max)
    }

    /// The speed in each of `count` equal parts of the whole amount, in bytes per second. The last one is only a part
    /// of its part. What has not arrived yet is not among them.
    pub fn speeds(&self, whole: u64, count: usize) -> Vec<f64> {
        let arrived = self.amount();
        let Some(first) = self.marks.get(..2).filter(|_| whole > 0 && count > 0) else { return Vec::new() };
        let (start, first) = (first[0], speed(first));
        let part = whole.max(arrived) as f64 / count as f64;
        let mut marks = self.marks.windows(2).peekable();
        // When an amount was there. It is only asked for larger and larger ones.
        let mut time = |amount: f64| {
            // What came before the first mark was as fast as what came after it.
            if amount <= start.0 as f64 {
                return f64::from(start.1) - (start.0 as f64 - amount) / first.max(1.0);
            }
            while marks.next_if(|pair| (pair[1].0 as f64) < amount && pair[1].0 < arrived).is_some() {}
            let Some(&&[(before, start), (after, end)]) = marks.peek() else { return 0.0 };
            let share = (amount - before as f64) / (after - before) as f64;
            f64::from(start) + share * f64::from(end - start)
        };
        let mut last = time(0.0);
        let parts = (arrived as f64 / part).ceil() as usize;
        let speed = |at: usize| {
            let (from, to) = (at as f64 * part, ((at + 1) as f64 * part).min(arrived as f64));
            let end = time(to);
            let took = end - std::mem::replace(&mut last, end);
            if took > 0.0 { (to - from) / took } else { 0.0 }
        };
        (0..parts.min(count)).map(speed).collect()
    }
}

/// Between two marks.
fn speed(marks: &[(u64, f32)]) -> f64 {
    let seconds = f64::from(marks[1].1 - marks[0].1);
    if seconds > 0.0 { (marks[1].0 - marks[0].0) as f64 / seconds } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn even(marks: impl IntoIterator<Item = (u64, f64)>) -> Course {
        let mut course = Course::default();
        marks.into_iter().for_each(|(amount, seconds)| course.mark(amount, seconds));
        course
    }

    #[test]
    fn the_width_is_the_amount() {
        // Twice as fast in the second half.
        let course = even([(100, 1.0), (200, 2.0), (400, 3.0), (600, 4.0)]);
        assert_eq!(course.speeds(800, 8), [100.0, 100.0, 200.0, 200.0, 200.0, 200.0]);
        assert_eq!(course.speeds(1200, 3), [400.0 / 3.0, 200.0]);
        assert_eq!((course.fastest(), Course::default().fastest()), (200.0, 0.0));
        assert_eq!((course.speeds(0, 8).len(), Course::default().speeds(800, 8).len()), (0, 0));
    }

    #[test]
    fn waiting_makes_a_part_slow() {
        let course = even([(100, 1.0), (200, 2.0), (200, 5.0), (300, 12.0)]);
        assert_eq!(course.speeds(300, 3), [100.0, 100.0, 10.0]);
    }

    #[test]
    fn long_downloads_need_no_more_room() {
        let course = even((1..5000u32).map(|at| (u64::from(at) * 10, f64::from(at))));
        assert!(course.marks.len() <= MOST);
        assert!(course.speeds(49_990, 10).iter().all(|speed| (speed - 10.0).abs() < 0.1));
        assert_eq!(course.amount(), 49_990);
    }
}
