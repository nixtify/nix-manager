//! A number over time: one column for each look, the newest at the right, with quiet lines that say how tall a column is.
//! A column is as bright as it is new, in all graphs alike.

use std::cell::RefCell;

use super::{
    picture::{Brush, Drawing, Paint, Side, Steps, TEXT, whole},
    record::{Course, EVERY, LOOKS},
};
use crate::ui::words;

/// With less room than this, numbers beside the lines would take it all. Then only the upper line has one, above it.
const LABELED: f32 = 200.0;
/// How wide a letter of a number is, and how many of them all numbers have room for, so that graphs below each other
/// begin at the same place.
const LETTERS: (f32, usize) = (8.5, 6);
/// Where the lines are, in parts of the height.
const MARKS: [f64; 2] = [1.0, 0.5];
/// In less height than this, there is only the upper line.
const HALVED: f32 = 90.0;
/// In less height than this, there are no words below.
const FOOT: f32 = 70.0;

/// How the columns are to be read.
#[derive(Clone)]
pub struct Scale {
    /// What a column as tall as the picture is worth.
    pub top: f64,
    /// Says a value with its unit.
    pub words: fn(f64) -> String,
    /// From here on it is too hot.
    pub hot: Option<f64>,
}

impl Scale {
    pub fn percent() -> Self {
        Self { top: 1.0, words: |part| format!("{:.0} %", part * 100.0), hot: None }
    }
}

struct Shown {
    course: Course,
    scale: Scale,
}

pub struct Columns {
    shown: RefCell<Shown>,
    color: Paint,
    /// Whether it says how far back it goes, in a line of words below. Without much height, there is none.
    has_foot: bool,
}

impl Columns {
    pub fn new(color: Paint, has_foot: bool) -> Self {
        let shown = Shown { course: Course::default(), scale: Scale::percent() };
        Self { shown: RefCell::new(shown), color, has_foot }
    }

    pub fn set(&self, course: &Course, scale: Scale) {
        self.shown.replace(Shown { course: course.clone(), scale });
    }
}

/// Where the columns begin, right of the numbers.
fn left(width: f64, scale: &Scale) -> f64 {
    if width < whole(LABELED) {
        return 0.0;
    }
    let longest = MARKS.map(|mark| (scale.words)(mark * scale.top).chars().count());
    whole(longest.into_iter().fold(LETTERS.1, usize::max) as f32 * LETTERS.0 + 8.0)
}

/// Where the ground is, if there is a line of words below it.
pub fn ground(brush: &Brush) -> f64 {
    brush.height - whole(TEXT + 4.0)
}

impl Drawing for Columns {
    fn draw(&self, brush: &Brush, at: Option<(f64, f64)>) {
        let shown = self.shown.borrow();
        let Shown { course, scale } = &*shown;
        let palette = &brush.palette;
        let left = left(brush.width, scale);
        let letter = whole(TEXT);
        // Half of the upper number is above its line.
        let has_foot = self.has_foot && brush.height >= whole(FOOT);
        let is_above = left == 0.0 && brush.height >= whole(FOOT);
        // Beside the line, half of the number is above it.
        let top = if is_above { whole(TEXT + 2.0) } else { (letter / 2.0).round() };
        let ground = if has_foot { ground(brush) } else { brush.height };
        let tall = ground - top;
        let quiet = palette.outline.mix(palette.on_surface_variant, 0.5);
        let marks = if tall < whole(HALVED) { &MARKS[..1] } else { &MARKS };
        for mark in marks {
            let y = ground - mark * tall;
            brush.line((left, brush.width), y, palette.surface_highest);
            let text = (scale.words)(mark * scale.top);
            if left > 0.0 {
                brush.text(&text, Side::Before, (left - whole(8.0), y), quiet);
            } else if is_above && *mark == 1.0 {
                brush.text(&text, Side::After, (0.0, letter / 2.0), quiet);
            }
        }
        let steps = Steps::shared((left, brush.width), LOOKS);
        let pointed = at.and_then(|(x, _)| steps.at(x));
        let least = whole(3.0);
        for column in 0..steps.count {
            let (x, wide) = steps.part(column);
            let value = course.back(steps.count - 1 - column);
            let part = value.map_or(0.0, |value| (value / scale.top.max(f64::MIN_POSITIVE)).clamp(0.0, 1.0));
            let high = (part * tall).round().max(least);
            let place = (x, ground - high, wide, high);
            let Some(value) = value else {
                // Nobody looked, and that is not the same as nothing to do.
                brush.line((x, x + wide), ground - 1.0, brush.empty());
                continue;
            };
            let is_hot = scale.hot.is_some_and(|hot| value >= hot);
            let color = if is_hot { palette.error } else { (self.color)(palette) };
            let age = (column + 1) as f64 / steps.count as f64;
            let light = match pointed {
                Some(pointed) if pointed == column => 1.0,
                Some(_) => 0.3,
                None => 0.3 + 0.7 * age,
            };
            brush.block(place, brush.tone(color, light));
        }
        if has_foot {
            let y = brush.height - letter / 2.0;
            brush.text(&span(), Side::After, (left, y), quiet);
        }
    }

    fn say(&self, (width, _): (f64, f64), (x, _): (f64, f64)) -> Option<String> {
        let shown = self.shown.borrow();
        let steps = Steps::shared((left(width, &shown.scale), width), LOOKS);
        let back = steps.count - 1 - steps.at(x)?;
        let value = shown.course.back(back)?;
        Some(format!("{}, {}", (shown.scale.words)(value), when(back)))
    }
}

/// How far back all graphs go.
pub fn span() -> String {
    format!("last {} s", LOOKS as u64 * EVERY.as_secs())
}

/// How long ago it was, by the number of looks since then.
pub fn when(looks: usize) -> String {
    match looks as u64 * EVERY.as_secs() {
        0 => "now".into(),
        seconds => format!("{} ago", words::short_span(seconds)),
    }
}

/// The next larger number that people like to read, for a scale without an end.
pub fn round_up(value: f64) -> f64 {
    let ten = 10f64.powf(value.max(f64::MIN_POSITIVE).log10().floor());
    let nice = [1.0, 2.0, 5.0, 10.0].into_iter().find(|step| value <= step * ten * 1.0001);
    nice.unwrap_or(10.0) * ten
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scale_ends_at_a_nice_number() {
        for (value, end) in [(0.7, 1.0), (1.0, 1.0), (1.2, 2.0), (34.0, 50.0), (0.03, 0.05), (512.0, 1000.0)]
        {
            assert!((round_up(value) - end).abs() < 1e-9, "{value}");
        }
    }

    #[test]
    fn time_is_said_in_a_few_letters() {
        assert_eq!([0, 12, 30, 75].map(when), ["now", "24 s ago", "1 min ago", "2 min 30 s ago"]);
        assert_eq!(span(), "last 90 s");
    }
}
