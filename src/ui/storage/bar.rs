//! The whole store as one bar. Its parts stand side by side, each as long as its share, and the chosen one is lit.

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::{Rc, Weak},
};

use gtk::{cairo, prelude::*};

use super::super::{
    App,
    drawings::{block, paint, rounded},
    look,
    motion::{self, Spring},
    widgets::{px, pxf},
};
use crate::{
    engine::usage::Part,
    theme::{Color, Palette},
};

/// At 100%: how tall the bar is, how round its ends are, how large the sample of a color is, and how wide a part is at
/// least, so that everybody can see and hit it.
const TALL: f32 = 26.0;
const CORNER: f32 = 4.0;
const SAMPLE: f32 = 12.0;
const LEAST: f32 = 8.0;
/// How far the parts step back behind the chosen one, and the light of the one under the mouse.
const BACK: f32 = 0.25;
const POINTED: f64 = 0.3;
/// How fast a part takes its room, and its light.
const PULL: (f64, f64) = (60.0, 160.0);
/// A part of the whole that is too small to be shown.
const NOTHING: f64 = 0.000_01;

/// The color of a part. With a `light` of 1 it is the chosen one, and with 0 it steps back behind that.
fn tone(palette: &Palette, part: Part, light: f64) -> Color {
    // How it is told apart from the others, and what it is when it is lit. A dark one needs another color for that, or
    // it would not be the clearest.
    let (color, faded, lit) = match part {
        Part::System => (palette.primary, 0.0, palette.primary),
        Part::Programs => (palette.primary, 0.6, palette.primary.mix(palette.surface, 0.06)),
        Part::Other => (palette.on_surface_variant, 0.0, palette.primary.mix(palette.surface, 0.14)),
        Part::Older => (palette.primary, 0.6, palette.on_surface),
        Part::Free => (palette.error, 0.0, palette.error),
    };
    color.mix(palette.surface, faded).mix(palette.surface, BACK).mix(lit, light.clamp(0.0, 1.0) as f32)
}

/// Where each part begins and ends in a bar of this width. The sizes are parts of 1. What is there has at least so much
/// room, and the others give it away.
fn places(sizes: &[f64; 5], width: f64, least: f64) -> [Range<f64>; 5] {
    let wanted = sizes.map(|size| if size > NOTHING { (size * width).max(least) } else { 0.0 });
    let spare = wanted.map(|wide| (wide - least).max(0.0));
    let missing = wanted.iter().sum::<f64>() - sizes.iter().sum::<f64>() * width;
    let given = (missing / spare.iter().sum::<f64>().max(1.0)).min(1.0);
    let mut end = 0.0;
    std::array::from_fn(|part| {
        let start = end;
        end += wanted[part] - spare[part] * given;
        start.round()..end.round()
    })
}

/// A number for each part, on its way to another one.
#[derive(Default)]
struct Moving {
    now: [Spring; 5],
    goal: Cell<[f64; 5]>,
}

impl Moving {
    fn now(&self) -> [f64; 5] {
        self.now.each_ref().map(Spring::at)
    }

    fn jump(&self) {
        self.now.iter().zip(self.goal.get()).for_each(|(now, goal)| now.jump(goal));
    }

    /// Says whether one of them still moves.
    fn step(&self, seconds: f64, pull: f64) -> bool {
        let goals = self.now.iter().zip(self.goal.get());
        // All of them, not only until the first one that does.
        goals.filter(|(now, goal)| now.step(*goal, seconds, pull, 0.0)).count() > 0
    }
}

pub struct Bar {
    pub area: gtk::DrawingArea,
    /// The colors of the parts, for the legend.
    pub samples: [gtk::DrawingArea; 5],
    /// How much of the bar each part takes, and how much light it has.
    sizes: Moving,
    lights: Moving,
    moves: Cell<bool>,
    chosen: Cell<Part>,
    pointed: Cell<Option<Part>>,
    /// The words for each part, for whoever points at it.
    hints: RefCell<[String; 5]>,
}

impl Bar {
    pub fn new(app: &Rc<App>) -> Rc<Self> {
        let bar = Rc::new_cyclic(|me: &Weak<Self>| Self {
            area: area(me, |bar, context, width, height| bar.draw(context, width, height)),
            samples: Part::ALL.map(|part| {
                let sample = area(me, move |bar, context, width, height| {
                    paint(context, tone(&look().palette, part, bar.lights.now[part as usize].at()), 1.0);
                    block(context, (0.0, 0.0, width, height));
                });
                sample.set_content_width(px(SAMPLE));
                sample.set_content_height(px(SAMPLE));
                sample.set_valign(gtk::Align::Center);
                sample
            }),
            sizes: Moving::default(),
            lights: Moving::default(),
            moves: Cell::default(),
            chosen: Cell::default(),
            pointed: Cell::default(),
            hints: RefCell::default(),
        });
        bar.area.set_content_height(px(TALL));
        bar.listen(app);
        bar
    }

    fn listen(self: &Rc<Self>, app: &Rc<App>) {
        self.area.set_has_tooltip(true);
        let me = Rc::downgrade(self);
        self.area.connect_query_tooltip(move |_, x, _, _, tooltip| {
            let Some(bar) = me.upgrade() else { return false };
            let part = bar.at(x.into());
            tooltip.set_text(part.map(|part| bar.hints.borrow()[part as usize].clone()).as_deref());
            part.is_some()
        });
        let (click, me, app) = (gtk::GestureClick::new(), Rc::downgrade(self), Rc::clone(app));
        click.connect_released(move |_, _, x, _| {
            if let Some(part) = me.upgrade().and_then(|bar| bar.at(x)) {
                app.choose_part(part);
            }
        });
        self.area.add_controller(click);
        let motion = gtk::EventControllerMotion::new();
        let me = Rc::downgrade(self);
        motion.connect_motion(move |_, x, _| {
            me.upgrade().inspect(|bar| bar.point(bar.at(x)));
        });
        let me = Rc::downgrade(self);
        motion.connect_leave(move |_| {
            me.upgrade().inspect(|bar| bar.point(None));
        });
        self.area.add_controller(motion);
    }

    /// `sizes` are parts of 1. What is missing is the empty end of the bar.
    pub fn show(self: &Rc<Self>, sizes: [f64; 5], chosen: Part, hints: [String; 5]) {
        self.hints.replace(hints);
        let is_first = self.sizes.goal.get() == [0.0; 5];
        let is_other = self.sizes.goal.replace(sizes) != sizes;
        self.chosen.set(chosen);
        let is_other = self.light() || is_other;
        if is_first {
            self.sizes.jump();
            self.lights.jump();
        }
        if is_other {
            self.set_off();
        }
    }

    fn point(self: &Rc<Self>, part: Option<Part>) {
        if self.pointed.replace(part) != part && self.light() {
            self.set_off();
        }
    }

    /// Decides who has how much light, and says whether that is different.
    fn light(&self) -> bool {
        let light = |part| match part {
            _ if part == self.chosen.get() => 1.0,
            _ if Some(part) == self.pointed.get() => POINTED,
            _ => 0.0,
        };
        let goal = Part::ALL.map(light);
        self.lights.goal.replace(goal) != goal
    }

    fn set_off(self: &Rc<Self>) {
        if !look().animations {
            self.sizes.jump();
            self.lights.jump();
        }
        if self.moves.replace(true) {
            return;
        }
        let me = Rc::downgrade(self);
        motion::run(&self.area, move |area, seconds| {
            let Some(bar) = me.upgrade() else { return false };
            let (grow, light) = (bar.sizes.step(seconds, PULL.0), bar.lights.step(seconds, PULL.1));
            area.queue_draw();
            bar.samples.iter().for_each(gtk::DrawingArea::queue_draw);
            bar.moves.set(grow || light);
            bar.moves.get()
        });
    }

    fn at(&self, x: f64) -> Option<Part> {
        let places = places(&self.sizes.now(), self.area.width().into(), pxf(LEAST).into());
        Part::ALL.into_iter().find(|part| places[*part as usize].contains(&x))
    }

    fn draw(&self, context: &cairo::Context, width: f64, height: f64) {
        let look = look();
        rounded(context, (0.0, 0.0, width, height), f64::from(pxf(CORNER) * look.corners));
        context.clip();
        paint(context, look.palette.surface.mix(look.palette.surface_highest, 0.6), 1.0);
        let _ = context.paint();
        let places = places(&self.sizes.now(), width, pxf(LEAST).into());
        let end = places[Part::ALL.len() - 1].end;
        for (part, light) in Part::ALL.into_iter().zip(self.lights.now()) {
            // Each goes on below the next ones. With an edge between two pixels, something else would shine through.
            let start = places[part as usize].start;
            if !places[part as usize].is_empty() {
                paint(context, tone(&look.palette, part, light), 1.0);
                context.rectangle(start, 0.0, end - start, height);
                let _ = context.fill();
            }
        }
    }
}

/// A picture that the bar draws.
fn area(bar: &Weak<Bar>, draw: impl Fn(&Bar, &cairo::Context, f64, f64) + 'static) -> gtk::DrawingArea {
    // The buttons of the legend say the same, and the keyboard reaches them.
    let area = gtk::DrawingArea::builder().accessible_role(gtk::AccessibleRole::Presentation).build();
    let bar = bar.clone();
    area.set_draw_func(move |_, context, width, height| {
        bar.upgrade().inspect(|bar| draw(bar, context, width.into(), height.into()));
    });
    area
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_are_as_long_as_their_share() {
        let ends = |sizes: &[f64; 5]| places(sizes, 1000.0, 10.0).map(|place| place.end);
        assert_eq!(ends(&[0.4, 0.1, 0.0, 0.3, 0.2]), [400.0, 500.0, 500.0, 800.0, 1000.0]);
        // After a clean up, the bar has an empty end.
        assert_eq!(ends(&[0.4, 0.1, 0.0, 0.3, 0.0]), [400.0, 500.0, 500.0, 800.0, 800.0]);
        assert_eq!(ends(&[0.0; 5]), [0.0; 5]);
    }

    #[test]
    fn small_parts_can_be_seen() {
        let places = places(&[0.98, 0.000_001, 0.003, 0.004, 0.012_999], 1000.0, 10.0);
        let wide = places.clone().map(|place| place.end - place.start);
        assert_eq!(wide, [967.0, 0.0, 10.0, 10.0, 13.0]);
        assert_eq!(places[4].end, 1000.0);
        // In a place that is much too small nobody gets less than nothing.
        let places = super::places(&[0.2; 5], 20.0, 10.0);
        assert!(places.iter().all(|place| place.end >= place.start));
    }

    #[test]
    fn parts_stand_side_by_side() {
        let places = places(&[0.33, 0.001, 0.21, 0.004, 0.455], 777.0, 8.0);
        assert!(places.windows(2).all(|two| two[0].end == two[1].start));
    }
}
