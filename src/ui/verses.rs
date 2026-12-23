//! The steps of a job like the lines of a song: the one that is sung now is large and open, those that are over spring
//! up and get small, and the next ones wait below.

use std::cell::{Cell, OnceCell, RefCell};

use gtk::{gdk, glib, graphene, gsk, pango, prelude::*, subclass::prelude::*};

use super::{
    look,
    motion::Spring,
    style::BODY,
    widgets::{column, px, pxf},
};
use crate::engine::live::StepState;

/// Size of the line that is sung, and how much of it the others have.
const TITLE: f32 = 34.0;
const SMALL: f64 = 0.62;
/// Room below a title before its content, and between two lines.
const INNER: f64 = 16.0;
const OUTER: f64 = 20.0;
/// Where the current line stands, as a part of the height.
const PLACE: f64 = 0.2;
/// How soft the edges at the top and at the bottom are, as a part of the height.
const EDGE: f32 = 0.12;

struct Verse {
    title: pango::Layout,
    note: pango::Layout,
    body: gtk::Box,
    state: Cell<StepState>,
    /// How much of the line is sung already.
    part: Cell<f64>,
    place: Spring,
    /// 1 for the large one, 0 for all others.
    size: Spring,
    sung: Spring,
    light: Spring,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Verses {
        pub(super) verses: OnceCell<Vec<Verse>>,
        pub(super) current: Cell<usize>,
        pub(super) last: Cell<i64>,
        /// Whether everything stands where it belongs at first.
        pub(super) is_settled: Cell<bool>,
        pub(super) heights: RefCell<Vec<i32>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Verses {
        const NAME: &'static str = "NixManagerVerses";
        type Type = super::Verses;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("verses");
            class.set_accessible_role(gtk::AccessibleRole::List);
        }
    }

    impl ObjectImpl for Verses {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Verses {
        fn measure(&self, orientation: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk::Orientation::Horizontal => (px(200.0), px(520.0), -1, -1),
                _ => (px(260.0), px(480.0), -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            self.obj().arrange(width, height);
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().draw(snapshot);
        }
    }
}

glib::wrapper! {
    pub struct Verses(ObjectSubclass<imp::Verses>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Verses {
    pub fn new(titles: &[&str]) -> Self {
        let verses: Self = glib::Object::new();
        verses.set_overflow(gtk::Overflow::Hidden);
        let line = |text: &str, size: f32, weight: pango::Weight| {
            let layout = verses.create_pango_layout(Some(text));
            let mut font = verses.pango_context().font_description().unwrap_or_default();
            font.set_absolute_size(f64::from(pxf(size)).round() * f64::from(pango::SCALE));
            font.set_weight(weight);
            layout.set_font_description(Some(&font));
            layout
        };
        let list = titles.iter().map(|title| {
            let body = column(16.0);
            body.set_parent(&verses);
            body.set_accessible_role(gtk::AccessibleRole::ListItem);
            body.update_property(&[gtk::accessible::Property::Label(title)]);
            Verse {
                title: line(title, TITLE, pango::Weight::Ultrabold),
                note: line("", BODY, pango::Weight::Medium),
                body,
                state: Cell::new(StepState::Waiting),
                part: Cell::default(),
                place: Spring::default(),
                size: Spring::default(),
                sung: Spring::default(),
                light: Spring::default(),
            }
        });
        let _ = verses.imp().verses.set(list.collect());
        verses.add_tick_callback(|verses, clock| {
            let now = clock.frame_time();
            let passed = (now - verses.imp().last.replace(now)).max(0) as f64 / 1e6;
            verses.move_on(passed);
            glib::ControlFlow::Continue
        });
        verses
    }

    fn verses(&self) -> &[Verse] {
        self.imp().verses.get().map_or(&[], Vec::as_slice)
    }

    /// Where the details of a step belong. They are only visible while it is sung.
    pub fn body(&self, step: usize) -> &gtk::Box {
        &self.verses()[step].body
    }

    /// What is known about a step: its state, how much of it is done, and a few words beside its title.
    pub fn tell(&self, step: usize, state: StepState, part: f64, note: &str) {
        let verse = &self.verses()[step];
        let is_new = verse.state.replace(state) != state;
        verse.part.set(part);
        if verse.note.text() != note {
            verse.note.set_text(note);
            self.queue_draw();
        }
        if is_new {
            let is_over = |verse: &Verse| matches!(verse.state.get(), StepState::Done | StepState::Skipped);
            let next = self.verses().iter().position(|verse| !is_over(verse));
            self.imp().current.set(next.unwrap_or(self.verses().len().saturating_sub(1)));
        }
    }

    /// Where every line belongs at the end of all movement.
    fn goals(&self, width: i32, height: i32) -> Vec<f64> {
        let current = self.imp().current.get();
        let mut heights = self.imp().heights.borrow_mut();
        heights.clear();
        let mut places = Vec::new();
        let mut at = 0.0;
        for (index, verse) in self.verses().iter().enumerate() {
            let tall = verse.body.measure(gtk::Orientation::Vertical, width).1;
            heights.push(tall);
            places.push(at);
            let title = f64::from(verse.title.pixel_size().1);
            at += f64::from(pxf(OUTER as f32));
            at += if index == current {
                title + if tall > 0 { f64::from(pxf(INNER as f32) + tall as f32) } else { 0.0 }
            } else {
                title * SMALL
            };
        }
        // The current one stays at its place, but its content must not run out at the bottom.
        let before = places.get(current).copied().unwrap_or(0.0);
        let own = places.get(current + 1).copied().unwrap_or(at) - before;
        let height = f64::from(height);
        let wanted = (height * PLACE).min(height - own).max(0.0).min(before.max(height * 0.04));
        places.iter().map(|place| place - before + wanted).collect()
    }

    fn move_on(&self, seconds: f64) {
        let own = self.imp();
        if self.width() == 0 || self.height() == 0 {
            return;
        }
        let goals = self.goals(self.width(), self.height());
        let current = own.current.get();
        let is_first = !own.is_settled.replace(true) || !look().animations;
        let mut moves = false;
        for (index, (verse, goal)) in self.verses().iter().zip(goals).enumerate() {
            let is_current = index == current;
            let far = index.abs_diff(current) as f64;
            let light = if is_current { 1.0 } else { (0.5 - far * 0.09).max(0.14) };
            let size = f64::from(u8::from(is_current));
            if is_first {
                verse.place.jump(goal);
                verse.size.jump(size);
                verse.light.jump(light);
                verse.sung.jump(verse.part.get());
                moves = true;
                continue;
            }
            // Lines further away follow a little later, like beads on a string.
            let pull = 190.0 / (1.0 + far * 0.28);
            for is_moving in [
                verse.place.step(goal, seconds, pull, 0.36),
                verse.size.step(size, seconds, 210.0, 0.34),
                verse.light.step(light, seconds, 120.0, 0.0),
                verse.sung.step(verse.part.get(), seconds, 60.0, 0.0),
            ] {
                moves |= is_moving;
            }
        }
        if moves {
            self.queue_allocate();
            self.queue_draw();
        }
    }

    fn title_height(verse: &Verse) -> f64 {
        f64::from(verse.title.pixel_size().1) * (SMALL + (1.0 - SMALL) * verse.size.at())
    }

    fn arrange(&self, width: i32, height: i32) {
        // New content can be higher, so its size is asked for again.
        let _ = self.goals(width, height);
        for (verse, tall) in self.verses().iter().zip(self.imp().heights.borrow().iter()) {
            let shown = verse.size.at();
            verse.body.set_child_visible(shown > 0.02);
            verse.body.set_opacity((shown * 1.6 - 0.6).clamp(0.0, 1.0));
            let top = verse.place.at() + Self::title_height(verse) + f64::from(pxf(INNER as f32));
            // It folds out from its title.
            let place = gsk::Transform::new()
                .translate(&graphene::Point::new(0.0, top as f32))
                .scale(1.0, (0.7 + 0.3 * shown) as f32);
            verse.body.allocate(width, (*tall).max(1), -1, Some(place));
        }
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let palette = &look().palette;
        let (width, height) = (self.width() as f32, self.height() as f32);
        let whole = graphene::Rect::new(0.0, 0.0, width, height);
        let (clear, solid) = (gdk::RGBA::new(0.0, 0.0, 0.0, 0.0), gdk::RGBA::BLACK);
        // Lines come and go softly.
        snapshot.push_mask(gsk::MaskMode::Alpha);
        let stops = [
            gsk::ColorStop::new(0.0, clear),
            gsk::ColorStop::new(EDGE * 0.6, solid),
            gsk::ColorStop::new(1.0 - EDGE, solid),
            gsk::ColorStop::new(1.0, clear),
        ];
        let line = |x: f32, y: f32| graphene::Point::new(x, y);
        snapshot.append_linear_gradient(&whole, &line(0.0, 0.0), &line(0.0, height), &stops);
        snapshot.pop();
        for verse in self.verses() {
            let light = verse.light.at() as f32;
            let scale = (SMALL + (1.0 - SMALL) * verse.size.at()) as f32;
            let (wide, tall) = verse.title.pixel_size();
            snapshot.save();
            snapshot.translate(&line(0.0, verse.place.at() as f32));
            snapshot.save();
            snapshot.scale(scale, scale);
            let is_failed = verse.state.get() == StepState::Failed;
            let color = if is_failed { palette.error } else { palette.on_surface };
            // The part that is not sung yet is dim, and the edge between them is soft.
            let sung = if verse.size.at() > 0.5 && !is_failed { verse.sung.at() as f32 } else { 1.0 };
            snapshot.append_layout(&verse.title, &color.rgba(light * if sung < 1.0 { 0.38 } else { 1.0 }));
            if sung > 0.0 && sung < 1.0 {
                let area = graphene::Rect::new(0.0, 0.0, wide as f32, tall as f32);
                let soft = 0.12;
                let edge = sung * (1.0 + soft);
                snapshot.push_mask(gsk::MaskMode::Alpha);
                let stops = [
                    gsk::ColorStop::new((edge - soft).clamp(0.0, 1.0), solid),
                    gsk::ColorStop::new(edge.clamp(0.001, 1.0), clear),
                ];
                snapshot.append_linear_gradient(&area, &line(0.0, 0.0), &line(wide as f32, 0.0), &stops);
                snapshot.pop();
                snapshot.append_layout(&verse.title, &color.rgba(light));
                snapshot.pop();
            }
            snapshot.restore();
            // On the same line as the title.
            let base = |layout: &pango::Layout| layout.baseline() as f32 / pango::SCALE as f32;
            let place = line(
                (wide as f32 * scale + pxf(14.0)).round(),
                (base(&verse.title) * scale - base(&verse.note)).round(),
            );
            if place.x() + verse.note.pixel_size().0 as f32 <= width {
                snapshot.translate(&place);
                snapshot.append_layout(&verse.note, &palette.on_surface_variant.rgba(light));
            }
            snapshot.restore();
        }
        for verse in self.verses() {
            if verse.body.is_child_visible() {
                self.snapshot_child(&verse.body, snapshot);
            }
        }
        snapshot.pop();
    }
}
