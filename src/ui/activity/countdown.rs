//! How long something will still take, as something that people can look at: it counts down like a clock, and only jumps
//! when it was really wrong.

use std::time::{Duration, Instant};

/// So far a clock may be from what is likely now, as a part of it.
const WRONG: f64 = 0.2;
/// What to say when hardly anything is left.
pub const ALMOST: &str = "Almost there";

#[derive(Debug, Default)]
pub struct Countdown {
    /// When it will be over.
    end: Option<Instant>,
}

impl Countdown {
    /// What to say now, if somebody thinks that it will still take so long.
    pub fn tell(&mut self, left: Option<Duration>, now: Instant) -> Option<Duration> {
        let left = left?;
        let shown = self.end.map(|end| end.saturating_duration_since(now));
        let is_right = shown
            .is_some_and(|shown| shown.abs_diff(left).as_secs_f64() <= (left.as_secs_f64() * WRONG).max(1.5));
        if !is_right {
            self.end = Some(now + left);
        }
        self.end.map(|end| end.saturating_duration_since(now))
    }
}

/// "About 4 min left". The further away the end is, the less exact are the words.
/// In the last moments it says `almost`.
pub fn words(left: Duration, what: &str, almost: &str) -> String {
    let seconds = left.as_secs_f64().round() as u64;
    let to = |step: u64| seconds.div_ceil(step) * step;
    match seconds {
        ..3 => almost.into(),
        3..20 => format!("About {} {what}", said(seconds)),
        20..60 => format!("About {} {what}", said(to(5))),
        60..300 => format!("About {} {what}", said(to(10))),
        _ => format!("About {} {what}", said(to(60))),
    }
}

fn said(seconds: u64) -> String {
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, 0, seconds) => format!("{seconds} s"),
        (0, minutes, 0) => format!("{minutes} min"),
        (0, minutes, seconds) => format!("{minutes} min {seconds:02} s"),
        (hours, 0, _) => format!("{hours} h"),
        (hours, minutes, _) => format!("{hours} h {minutes:02} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_counts_like_a_clock() {
        let start = Instant::now();
        let seconds = Duration::from_secs;
        let mut countdown = Countdown::default();
        let mut tell = |passed, left| countdown.tell(Some(seconds(left)), start + seconds(passed));
        assert_eq!(tell(0, 100), Some(seconds(100)));
        // Faster and slower for a moment, and nobody sees it.
        assert_eq!((tell(1, 90), tell(2, 110)), (Some(seconds(99)), Some(seconds(98))));
        assert_eq!((tell(3, 50), tell(4, 49)), (Some(seconds(50)), Some(seconds(49))));
        assert_eq!(countdown.tell(None, start), None);
    }

    #[test]
    fn the_end_is_said_roughly() {
        for (seconds, text) in [
            (0, "Almost there"),
            (7, "About 7 s left"),
            (41, "About 45 s left"),
            (58, "About 1 min left"),
            (71, "About 1 min 20 s left"),
            (299, "About 5 min left"),
            (1201, "About 21 min left"),
            (3600, "About 1 h left"),
            (4000, "About 1 h 07 min left"),
        ] {
            assert_eq!(words(Duration::from_secs(seconds), "left", ALMOST), text, "{seconds}");
        }
    }
}
