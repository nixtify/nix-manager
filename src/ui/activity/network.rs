//! How fast a download goes, as a small picture of the whole of it: its width is everything that will arrive, so
//! nothing in it ever moves, and what is missing can be seen as well.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk::prelude::*;

use super::{
    super::{
        drawings::{paint, rounded},
        look, motion,
        motion::Motor,
        pane::Pane,
        widgets::{line, px, pxf},
        words,
    },
    flow::Flow,
    phrase::Phrase,
};
use crate::engine::{course::Course, live::State};

/// Width of a column with the space behind it, and that space.
const STEP: (f32, f32) = (8.0, 3.0);
const TALL: f32 = 36.0;
/// How strong a column is that has arrived, and the newest one.
const PAST: f64 = 0.45;
const NOW: f64 = 0.95;
/// What nobody sees, as a part of the height and of the light.
const GRAIN: f64 = 0.01;
/// So many steps of light can be told apart.
const LIGHTS: f64 = 32.0;

pub struct Network {
    pub pane: Pane,
    now: Phrase,
    area: gtk::DrawingArea,
    columns: Rc<Columns>,
    motor: Motor<gtk::DrawingArea>,
    average: Phrase,
    fastest: Phrase,
}

/// What is drawn: what has arrived, and how much there will be.
#[derive(Default)]
struct Columns {
    shown: RefCell<(Course, u64)>,
    /// How tall each column is and how strong, both on the way to where they belong.
    columns: RefCell<Vec<(Flow, Flow)>>,
    /// The size that they are for.
    size: Cell<(f64, f64)>,
}

impl Network {
    pub fn new() -> Self {
        let pane = Pane::new("Network");
        let now = Phrase::hugging(&["mono", "quiet"]);
        pane.set_aside(&now);
        let area = gtk::DrawingArea::builder().hexpand(true).vexpand(true).content_height(px(TALL)).build();
        let columns: Rc<Columns> = Rc::default();
        let (drawn, moved) = (Rc::clone(&columns), Rc::clone(&columns));
        area.set_draw_func(move |_, context, width, height| {
            drawn.draw(context, f64::from(width), f64::from(height));
        });
        let motor = Motor::new(&area, move |area, seconds| {
            let (is_other, moves) = moved.step(seconds);
            if is_other {
                area.queue_draw();
            }
            moves
        });
        let foot = line(12.0);
        foot.set_margin_top(px(6.0));
        let (average, fastest) = (Phrase::new(18, &["mono", "quiet"]), Phrase::new(18, &["mono", "quiet"]));
        fastest.set_xalign(1.0);
        for part in [&average, &fastest] {
            part.set_hexpand(true);
            foot.append(part);
        }
        pane.add_row(&area);
        pane.add_row(&foot);
        foot.add_css_class("content");
        Self { pane, now, area, columns, motor, average, fastest }
    }

    pub fn show(&self, state: &State) {
        let rate = |name: &str, speed: Option<f64>| {
            speed.map(|speed| format!("{name} {}", words::rate(speed))).unwrap_or_default()
        };
        self.now.say(state.speed().map_or("Quiet".into(), words::rate));
        self.average.say(rate("average", state.average()));
        self.fastest.say(rate("fastest", Some(state.course.fastest()).filter(|fastest| *fastest > 0.0)));
        let is_new = {
            let shown = self.columns.shown.borrow();
            shown.0.amount() != state.course.amount() || shown.1 != state.to_receive
        };
        if is_new {
            self.columns.shown.replace((state.course.clone(), state.to_receive));
            self.columns.aim(!motion::may_play(&self.area));
            self.area.queue_draw();
            self.motor.wake();
        }
    }
}

impl Columns {
    /// Says where the columns belong now. They go there at once if they have to.
    fn aim(&self, at_once: bool) {
        let space = f64::from(pxf(STEP.1)).round();
        let count = ((self.size.get().0 + space) / f64::from(pxf(STEP.0)).round()).floor().max(1.0) as usize;
        let mut columns = self.columns.borrow_mut();
        let has_other = columns.len() != count;
        columns.resize_with(count, || (Flow::new(GRAIN), Flow::new(GRAIN)));
        let (course, whole) = &*self.shown.borrow();
        let speeds = course.speeds(*whole, count);
        // One burst must not make everything else look slow.
        let mut sorted = speeds.clone();
        sorted.sort_by(f64::total_cmp);
        let most = sorted.get(sorted.len() * 9 / 10).map_or(1.0, |speed| (speed * 1.2).max(1.0));
        for (at, (tall, light)) in columns.iter().enumerate() {
            let speed = speeds.get(at).map_or(0.0, |speed| (speed / most).min(1.0));
            tall.aim(speed);
            light.aim(match at + 1 {
                next if next == speeds.len() => NOW,
                next if next < speeds.len() => PAST,
                _ => 0.0,
            });
            if at_once || has_other {
                tall.arrive();
                light.arrive();
            }
        }
    }

    /// Moves on by some seconds. Says whether it looks different now, and whether it still moves.
    fn step(&self, seconds: f64) -> (bool, bool) {
        let (mut is_other, mut moves) = (false, false);
        for (tall, light) in self.columns.borrow().iter() {
            let looks = || ((tall.at() * self.size.get().1).round(), (light.at() * LIGHTS).round());
            let before = looks();
            moves |= tall.step(seconds) | light.step(seconds);
            is_other |= looks() != before;
        }
        (is_other, moves)
    }

    fn draw(&self, context: &gtk::cairo::Context, width: f64, height: f64) {
        if self.size.replace((width, height)).0 != width {
            self.aim(true);
        }
        let look = look();
        let columns = self.columns.borrow();
        let space = f64::from(pxf(STEP.1)).round();
        // The first column begins at the left edge, and the last one ends at the right one.
        let step = (width + space) / columns.len() as f64;
        let least = f64::from(pxf(2.0)).round();
        for (at, (tall, light)) in columns.iter().enumerate() {
            let tall = (tall.at() * height).round().max(least);
            let left = (at as f64 * step).round();
            rounded(
                context,
                (left, height - tall, step.round() - space, tall),
                f64::from(pxf(1.5) * look.corners),
            );
            let color = look.palette.surface_highest.mix(look.palette.secondary, light.at() as f32);
            paint(context, color, 1.0);
            let _ = context.fill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_grow_to_their_place() {
        let columns = Columns::default();
        let mut course = Course::default();
        for second in 1..=10 {
            course.mark(second * 1_000_000, second as f64);
        }
        columns.shown.replace((course, 20_000_000));
        columns.size.set((200.0, 40.0));
        columns.aim(true);
        let light = |at: usize| columns.columns.borrow()[at].1.at();
        assert_eq!((light(0), light(columns.columns.borrow().len() - 1)), (PAST, 0.0));
        // The same number of columns as before, so what is new only grows.
        let (mut course, _) = columns.shown.take();
        course.mark(20_000_000, 20.0);
        columns.shown.replace((course, 20_000_000));
        columns.aim(false);
        let last = columns.columns.borrow().len() - 1;
        assert!(light(last) == 0.0 && columns.step(0.05) == (true, true) && light(last) > 0.0);
        while columns.step(0.05).1 {}
        assert_eq!(light(last), NOW);
    }
}
