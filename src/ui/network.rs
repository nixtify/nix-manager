//! How fast a download goes, as a small picture of the whole of it: its width is everything that will arrive, so
//! nothing in it ever moves, and what is missing can be seen as well.

use std::{cell::RefCell, rc::Rc};

use gtk::prelude::*;

use super::{
    drawings::{paint, rounded},
    look,
    pane::Pane,
    widgets::{fixed, label, line, px, pxf, set_text},
    words,
};
use crate::engine::{course::Course, live::State};

/// Width of a column with the space behind it, and that space.
const STEP: (f32, f32) = (8.0, 3.0);
const TALL: f32 = 36.0;
/// How strong a column is that has arrived, and the newest one.
const PAST: f32 = 0.45;
const NOW: f32 = 0.95;

pub struct Network {
    pub pane: Pane,
    now: gtk::Label,
    area: gtk::DrawingArea,
    /// What has arrived, and how much there will be.
    shown: Rc<RefCell<(Course, u64)>>,
    foot: gtk::Box,
    average: gtk::Inscription,
    fastest: gtk::Inscription,
    pointer: gtk::EventControllerMotion,
}

impl Network {
    pub fn new() -> Self {
        let pane = Pane::new("Network");
        let now = label("", &["mono", "quiet"]);
        pane.set_aside(&now);
        let area = gtk::DrawingArea::builder().hexpand(true).vexpand(true).content_height(px(TALL)).build();
        let shown: Rc<RefCell<(Course, u64)>> = Rc::default();
        let drawn = Rc::clone(&shown);
        area.set_draw_func(move |_, context, width, height| {
            let (course, whole) = &*drawn.borrow();
            draw(context, f64::from(width), f64::from(height), course, *whole);
        });
        let foot = line(12.0);
        foot.set_margin_top(px(6.0));
        let (average, fastest) = (fixed(18, &["mono", "quiet"]), fixed(18, &["mono", "quiet"]));
        fastest.set_xalign(1.0);
        for part in [&average, &fastest] {
            part.set_hexpand(true);
            foot.append(part);
        }
        pane.add_row(&area);
        pane.add_row(&foot);
        foot.add_css_class("content");
        let pointer = gtk::EventControllerMotion::new();
        let pointed = foot.downgrade();
        pointer.connect_contains_pointer_notify(move |pointer| {
            if let Some(foot) = pointed.upgrade() {
                foot.set_opacity(f64::from(u8::from(pointer.contains_pointer())));
            }
        });
        pane.add_controller(pointer.clone());
        Self { pane, now, area, shown, foot, average, fastest, pointer }
    }

    /// Whoever points at it wants to know more, and so does somebody who wants to see everything.
    pub fn show(&self, state: &State, is_detailed: bool) {
        self.foot.set_opacity(f64::from(u8::from(is_detailed || self.pointer.contains_pointer())));
        let speed = state.speed();
        set_text(&self.now, &speed.map_or("Quiet".into(), words::rate));
        self.average
            .set_text(state.average().map(|speed| format!("average {}", words::rate(speed))).as_deref());
        let fastest = state.course.fastest();
        self.fastest
            .set_text((fastest > 0.0).then(|| format!("fastest {}", words::rate(fastest))).as_deref());
        let is_new = {
            let shown = self.shown.borrow();
            shown.0.amount() != state.course.amount() || shown.1 != state.to_receive
        };
        if is_new {
            self.shown.replace((state.course.clone(), state.to_receive));
            self.area.queue_draw();
        }
    }
}

fn draw(context: &gtk::cairo::Context, width: f64, height: f64, course: &Course, whole: u64) {
    let look = look();
    let (step, space) = (f64::from(pxf(STEP.0)).round(), f64::from(pxf(STEP.1)).round());
    let count = ((width + space) / step).floor().max(1.0) as usize;
    // The first column begins at the left edge, and the last one ends at the right one.
    let step = (width + space) / count as f64;
    let speeds = course.speeds(whole, count);
    // One burst must not make everything else look slow.
    let mut sorted = speeds.clone();
    sorted.sort_by(f64::total_cmp);
    let most = sorted.get(sorted.len() * 9 / 10).map_or(1.0, |speed| (speed * 1.2).max(1.0));
    let least = f64::from(pxf(2.0)).round();
    for column in 0..count {
        let (tall, strength) = match speeds.get(column) {
            Some(speed) if column + 1 == speeds.len() => ((speed / most).min(1.0) * height, NOW),
            Some(speed) => ((speed / most).min(1.0) * height, PAST),
            None => (0.0, 0.0),
        };
        let tall = tall.round().max(least);
        let left = (column as f64 * step).round();
        rounded(
            context,
            (left, height - tall, step.round() - space, tall),
            f64::from(pxf(1.5) * look.corners),
        );
        paint(context, look.palette.surface_highest.mix(look.palette.secondary, strength), 1.0);
        let _ = context.fill();
    }
}
