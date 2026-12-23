//! What is being read, deleted or started right now: a few lines that move up, the newest still being decoded.

use std::{cell::Cell, cell::RefCell, collections::VecDeque, time::Instant};

use gtk::{glib, graphene, pango, prelude::*, subclass::prelude::*};

use super::{
    logo::decoded,
    look, motion,
    motion::Spring,
    widgets::{px, pxf},
};
use crate::engine::live::Step;

/// Room for one line, and the size of its letters.
const LINE: f32 = 24.0;
const LETTER: f32 = 13.0;
/// How long a line needs to be decoded, and how long it stays the newest at least, in seconds.
const DECODES: f64 = 0.35;
const PACE: f64 = 0.14;
/// With more lines than this waiting, the ones in between are left out.
const WAITING: usize = 8;

struct Entry {
    name: String,
    detail: String,
    since: Instant,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Ticker {
        pub(super) rows: Cell<usize>,
        pub(super) lines: RefCell<VecDeque<Entry>>,
        /// How many lines of the step were shown or left out.
        pub(super) told: Cell<usize>,
        /// How far the lines still have to move up, as a part of a line.
        pub(super) offset: Spring,
        pub(super) moves: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Ticker {
        const NAME: &'static str = "NixManagerTicker";
        type Type = super::Ticker;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("ticker");
            // Hundreds of names in a second are nothing that anybody wants to hear.
            class.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for Ticker {}

    impl WidgetImpl for Ticker {
        fn measure(&self, orientation: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            let tall = px(LINE) * self.rows.get() as i32;
            if orientation == gtk::Orientation::Horizontal {
                (px(80.0), px(400.0), -1, -1)
            } else {
                (tall, tall, -1, -1)
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().draw(snapshot);
        }
    }
}

glib::wrapper! {
    pub struct Ticker(ObjectSubclass<imp::Ticker>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Ticker {
    pub fn new(rows: usize) -> Self {
        let ticker: Self = glib::Object::new();
        ticker.imp().rows.set(rows);
        ticker.set_overflow(gtk::Overflow::Hidden);
        ticker
    }

    /// Takes what the step has said since the last time.
    pub fn show(&self, step: &Step) {
        let own = self.imp();
        let waiting = step.told.saturating_sub(own.told.get());
        let is_early =
            own.lines.borrow().back().is_some_and(|last| last.since.elapsed().as_secs_f64() < PACE);
        if waiting == 0 || is_early {
            return;
        }
        let back = if waiting > WAITING { 1 } else { waiting };
        own.told.set(step.told - back + 1);
        let Some(line) = step.lines.len().checked_sub(back).and_then(|at| step.lines.get(at)) else { return };
        {
            let mut lines = own.lines.borrow_mut();
            lines.push_back(Entry {
                name: line.name.clone(),
                detail: line.detail.clone(),
                since: Instant::now(),
            });
            // One more than there is room for, because it is still on its way out.
            while lines.len() > own.rows.get() + 1 {
                lines.pop_front();
            }
        }
        self.queue_draw();
        if !look().animations {
            return;
        }
        own.offset.jump((own.offset.at() + 1.0).min(1.5));
        if !own.moves.replace(true) {
            motion::run(self, |ticker, seconds| {
                let own = ticker.imp();
                let rolls = own.offset.step(0.0, seconds, 420.0, 0.0);
                let last = own.lines.borrow().back().map(|last| last.since.elapsed().as_secs_f64());
                let moves = rolls || last.is_some_and(|age| age < DECODES + 0.1);
                own.moves.set(moves);
                ticker.queue_draw();
                moves
            });
        }
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let look = look();
        let palette = &look.palette;
        let own = self.imp();
        let layout = self.create_pango_layout(None);
        let mut font = pango::FontDescription::from_string("monospace");
        font.set_absolute_size(f64::from(pxf(LETTER)).round() * f64::from(pango::SCALE));
        layout.set_font_description(Some(&font));
        layout.set_ellipsize(pango::EllipsizeMode::Middle);
        let (width, rows) = (self.width() as f32, own.rows.get());
        let lines = own.lines.borrow();
        for (back, entry) in lines.iter().rev().enumerate() {
            // It fills from the top, and only then everything moves up.
            let row = lines.len().min(rows) as f64 - 1.0 - back as f64;
            let row = if lines.len() > rows { row + own.offset.at() } else { row };
            let light = (1.0 - (back as f64 - own.offset.at()).max(0.0) / rows as f64).clamp(0.0, 1.0) as f32;
            let age = if look.animations { entry.since.elapsed().as_secs_f64() / DECODES } else { 1.0 };
            let top = (row * f64::from(px(LINE))) as f32;
            let write = |text: &str, color: gtk::gdk::RGBA, is_right: bool, room: f32| -> f32 {
                layout.set_text(text);
                layout.set_width((room as i32).max(1) * pango::SCALE);
                let (wide, tall) = layout.pixel_size();
                let left = if is_right { width - wide as f32 } else { 0.0 };
                snapshot.save();
                snapshot.translate(&graphene::Point::new(
                    left.round(),
                    top + ((px(LINE) - tall) as f32 / 2.0).round(),
                ));
                snapshot.append_layout(&layout, &color);
                snapshot.restore();
                wide as f32
            };
            let mut taken = 0.0;
            if !entry.detail.is_empty() {
                let color = palette.on_surface_variant.rgba(light);
                taken = write(&entry.detail, color, true, width * 0.5) + pxf(16.0);
            }
            let color = if back == 0 { palette.primary } else { palette.on_surface };
            // The newest one comes from below the edge. It gets its light on the way, so that nobody sees it cut.
            let enters = if lines.len() > rows { own.offset.at().clamp(0.0, 1.0) } else { 0.0 };
            let light = if back == 0 { (1.0 - enters).sqrt() as f32 } else { light * 0.8 };
            write(&decoded(&entry.name, age), color.rgba(light), false, width - taken);
        }
    }
}
