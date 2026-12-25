//! A number over the last minutes: one column for each look, the newest at the right, with quiet lines that say how tall
//! a column is.

use std::cell::RefCell;

use super::{
    picture::{Brush, Drawing, Paint, Side, Steps, TEXT, whole},
    record::{Course, EVERY},
};
use crate::ui::words;

/// A column with its gap, and the gap.
const COLUMN: (f32, f32) = (8.0, 2.5);
/// With less room than this, numbers beside the lines would take it all. Then there are only the lines.
const LABELED: (f32, f32) = (200.0, 56.0);
/// In less height than this, there is only the upper line.
const HALVED: f32 = 90.0;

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
    is_bright: bool,
}

pub struct Columns {
    shown: RefCell<Shown>,
    color: Paint,
    /// Whether there is a line of words below, about how far back it goes.
    has_foot: bool,
}

impl Columns {
    pub fn new(color: Paint, has_foot: bool) -> Self {
        let shown = Shown { course: Course::default(), scale: Scale::percent(), is_bright: true };
        Self { shown: RefCell::new(shown), color, has_foot }
    }

    /// The one that matters most right now is bright, and all others step back.
    pub fn set(&self, course: &Course, scale: Scale, is_bright: bool) {
        self.shown.replace(Shown { course: course.clone(), scale, is_bright });
    }

    /// How many looks fit into this width, for a scale that depends on what can be seen.
    pub fn fitting(width: i32) -> usize {
        steps(f64::from(width), 0.0).count
    }
}

/// Where the columns are, right of the numbers.
fn steps(width: f64, left: f64) -> Steps {
    Steps::fitting((left, width), whole(COLUMN.0), whole(COLUMN.1))
}

fn left(width: f64) -> f64 {
    if width < whole(LABELED.0) { 0.0 } else { whole(LABELED.1) }
}

/// Where the ground is, if there is a line of words below it.
pub fn ground(brush: &Brush) -> f64 {
    brush.height - whole(TEXT + 4.0)
}

impl Drawing for Columns {
    fn draw(&self, brush: &Brush, at: Option<(f64, f64)>) {
        let shown = self.shown.borrow();
        let Shown { course, scale, is_bright } = &*shown;
        let palette = &brush.palette;
        let left = left(brush.width);
        let letter = whole(TEXT);
        // Half of the upper number is above its line.
        let (top, ground) =
            ((letter / 2.0).round(), if self.has_foot { ground(brush) } else { brush.height });
        let tall = ground - top;
        let quiet = palette.outline.mix(palette.on_surface_variant, 0.5);
        let marks: &[f64] = if tall < whole(HALVED) { &[1.0] } else { &[0.5, 1.0] };
        for mark in marks {
            let y = ground - mark * tall;
            brush.line((left, brush.width), y, palette.surface_highest);
            if left > 0.0 {
                let text = (scale.words)(mark * scale.top);
                brush.text(&text, Side::Before, (left - whole(8.0), y), quiet);
            }
        }
        let steps = steps(brush.width, left);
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
            let age = column as f64 / steps.count as f64;
            let light = match pointed {
                Some(pointed) if pointed == column => 1.0,
                Some(_) => 0.3,
                None => (0.3 + 0.7 * age) * if *is_bright { 1.0 } else { 0.6 },
            };
            brush.block(place, brush.tone(color, light));
        }
        if self.has_foot {
            let span = span(steps.count);
            let y = brush.height - letter / 2.0;
            brush.text(&span, Side::After, (left, y), quiet);
        }
    }

    fn say(&self, (width, _): (f64, f64), (x, _): (f64, f64)) -> Option<String> {
        let shown = self.shown.borrow();
        let steps = steps(width, left(width));
        let back = steps.count - 1 - steps.at(x)?;
        let value = shown.course.back(back)?;
        Some(format!("{}, {}", (shown.scale.words)(value), when(back)))
    }
}

/// How much time so many looks are, in words that are easy to read: nobody has to know it to the second.
fn span(looks: usize) -> String {
    match looks as u64 * EVERY.as_secs() {
        seconds @ ..105 => match (seconds + 5) / 10 * 10 {
            60 => "last minute".into(),
            seconds => format!("last {seconds} s"),
        },
        seconds => format!("last {} min", (seconds + 30) / 60),
    }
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
        let spans = ["last 40 s", "last minute", "last 90 s", "last 2 min", "last 3 min"];
        assert_eq!([21, 29, 46, 55, 80].map(span), spans);
    }
}
