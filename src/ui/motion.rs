//! Movement for the parts that are drawn by hand.

use std::{cell::Cell, rc::Rc, time::Duration};

use gtk::{gio, glib, prelude::*};

/// A number that runs after another one like something on a spring.
#[derive(Default)]
pub struct Spring {
    at: Cell<f64>,
    speed: Cell<f64>,
}

impl Spring {
    pub fn at(&self) -> f64 {
        self.at.get()
    }

    pub fn jump(&self, to: f64) {
        self.at.set(to);
        self.speed.set(0.0);
    }

    /// Whether it will not leave this distance to the goal any more.
    pub fn is_near(&self, goal: f64, distance: f64) -> bool {
        (goal - self.at.get()).abs() < distance && self.speed.get().abs() < distance * 10.0
    }

    /// Moves on by some seconds. The higher the `pull`, the faster it is. A `bounce` of 0 stops right at the goal, 1
    /// swings for long. Says whether it still moves.
    pub fn step(&self, goal: f64, seconds: f64, pull: f64, bounce: f64) -> bool {
        let brake = 2.0 * pull.sqrt() * (1.0 - bounce);
        // Small steps, because one large one would throw the spring off after a pause.
        let steps = (seconds / 0.004).ceil().clamp(1.0, 25.0);
        let step = seconds.min(0.1) / steps;
        for _ in 0..steps as u32 {
            let speed = self.speed.get() + ((goal - self.at.get()) * pull - self.speed.get() * brake) * step;
            self.speed.set(speed);
            self.at.set(self.at.get() + speed * step);
        }
        let moves = (goal - self.at.get()).abs() > 0.001 || self.speed.get().abs() > 0.01;
        if !moves {
            self.jump(goal);
        }
        moves
    }
}

/// Calls `step` before every picture with the time since the last one, for as long as it says that something moves.
/// Nothing runs in between, so a window that stands still costs nothing.
pub fn run<W: IsA<gtk::Widget>>(widget: &W, step: impl Fn(&W, f64) -> bool + 'static) {
    let last = Cell::new(None::<i64>);
    widget.add_tick_callback(move |widget, clock| {
        let now = clock.frame_time();
        let passed = last
            .replace(Some(now))
            .map_or(1.0 / 60.0, |last| Duration::from_micros((now - last).max(0) as u64).as_secs_f64());
        #[cfg(debug_assertions)]
        let passed = super::film::step().unwrap_or(passed);
        if step(widget, passed) { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
    });
}

/// Does something again and again, but only while the widget is on the screen.
pub fn repeat<W: IsA<gtk::Widget>>(widget: &W, every: Duration, step: impl Fn(&W) + 'static) {
    let (step, running) = (Rc::new(step), Rc::new(Cell::new(None::<glib::SourceId>)));
    let begins = Rc::clone(&running);
    widget.connect_map(move |widget| {
        let (widget, step) = (widget.downgrade(), Rc::clone(&step));
        begins.set(Some(glib::timeout_add_local(every, move || {
            widget.upgrade().iter().for_each(|widget| step(widget));
            glib::ControlFlow::Continue
        })));
    });
    widget.connect_unmap(move |_| {
        if let Some(timer) = running.take() {
            timer.remove();
        }
    });
}

/// Whether something may move that says nothing: not for people who want no animations or save power, and not where
/// nobody can see it.
pub fn may_play(widget: &impl IsA<gtk::Widget>) -> bool {
    let window = widget.root().and_downcast::<gtk::Window>();
    super::look().animations
        && window.is_some_and(|window| !window.is_suspended())
        && !gio::PowerProfileMonitor::get_default().is_power_saver_enabled()
}

/// How far something on its way is from its place, in whole pixels of the monitor. With parts of a pixel, lines and
/// letters shimmer until it stands still.
pub fn whole(widget: &impl IsA<gtk::Widget>, away: f64) -> f64 {
    let scale = widget.native().and_then(|native| native.surface()).map_or(1.0, |surface| surface.scale());
    (away * scale).round() / scale
}

/// Makes something visible that is on its way in, and never less visible than before. A spring falls back behind its
/// goal, and GTK draws what is not quite opaque in another way: text would flicker once more at the very end.
pub fn light_up(widget: &impl IsA<gtk::Widget>, arrived: f64) {
    if arrived > widget.opacity() {
        widget.set_opacity(arrived.min(1.0));
    }
}

/// Lets something come in from a little below, as if it was thrown there. Several of them come one after another.
pub fn rise(widget: &impl IsA<gtk::Widget>, turn: usize) {
    if !super::look().animations {
        return;
    }
    let (spring, waited) = (Spring::default(), Cell::new(0.0));
    let far = f64::from(super::widgets::px(56.0));
    let margin = widget.margin_top();
    widget.set_opacity(0.0);
    widget.set_margin_top(margin + far as i32);
    run(widget.upcast_ref::<gtk::Widget>(), move |widget, seconds| {
        waited.set(waited.get() + seconds);
        if waited.get() < turn as f64 * 0.06 {
            return true;
        }
        let moves = spring.step(1.0, seconds, 170.0, 0.38);
        light_up(widget, spring.at());
        // A margin cannot be negative, so whoever stands at the very top does not swing over.
        widget.set_margin_top((f64::from(margin) + far * (1.0 - spring.at())).round().max(0.0) as i32);
        moves
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn springs_arrive() {
        for bounce in [0.0, 0.5] {
            let spring = Spring::default();
            let mut highest: f64 = 0.0;
            for _ in 0..60 {
                spring.step(1.0, 1.0 / 60.0, 900.0, bounce);
                highest = highest.max(spring.at());
            }
            assert_eq!(spring.at(), 1.0);
            assert_eq!(highest > 1.02, bounce > 0.0);
        }
    }
}
