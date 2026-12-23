//! The steps of a job like the lines of a song: the one that is sung now is large and open, those that are over spring
//! up and get small, and the next ones wait below.

use std::cell::{Cell, OnceCell, RefCell};

use gtk::{gdk, glib, graphene, gsk, pango, prelude::*, subclass::prelude::*};

use super::{
    look, motion,
    motion::Spring,
    style::BODY,
    widgets::{column, px, pxf},
};
use crate::engine::live::StepState;

/// Size of the line that is sung, where there is little room as well, and how much of it the others have.
const TITLE: (f32, f32) = (34.0, 27.0);
const SMALL: f64 = 0.62;
/// Room below a title before its content, between two lines, and between a line and its note.
const INNER: f32 = 18.0;
const OUTER: f32 = 18.0;
const NOTE: f32 = 14.0;
/// Where the current line stands, as a part of the height. Three lines fit above it.
const PLACE: f64 = 0.19;
/// How soft the edges at the top and at the bottom are, as a part of the height.
const EDGE: f64 = 0.12;

struct Verse {
    title: pango::Layout,
    note: pango::Layout,
    body: gtk::Box,
    state: Cell<StepState>,
    /// How much of the line is sung already.
    part: Cell<f64>,
    place: Spring,
    /// Where it really is, because lines push each other away.
    top: Cell<f64>,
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
        /// Whether the lines come in from below at first, or simply stand there.
        pub(super) arrives: Cell<bool>,
        /// Whether every line has a place already.
        pub(super) is_settled: Cell<bool>,
        pub(super) moves: Cell<bool>,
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
                _ => (px(160.0), px(480.0), -1, -1),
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
    /// One line for each title. After the last one, there is room for the result.
    pub fn new(titles: &[&str], arrives: bool) -> Self {
        let verses: Self = glib::Object::new();
        verses.set_overflow(gtk::Overflow::Hidden);
        let size = if super::narrow() { TITLE.1 } else { TITLE.0 };
        let line = |text: &str, size: f32, weight: pango::Weight| {
            let layout = verses.create_pango_layout(Some(text));
            let mut font = verses.pango_context().font_description().unwrap_or_default();
            font.set_absolute_size(f64::from(pxf(size)).round() * f64::from(pango::SCALE));
            font.set_weight(weight);
            layout.set_font_description(Some(&font));
            layout.set_ellipsize(pango::EllipsizeMode::End);
            layout.set_single_paragraph_mode(true);
            layout
        };
        let list = titles.iter().chain([&""]).map(|title| {
            let body = column(18.0);
            body.set_parent(&verses);
            body.set_child_visible(false);
            body.set_accessible_role(gtk::AccessibleRole::ListItem);
            Verse {
                title: line(title, size, pango::Weight::Ultrabold),
                note: line("", BODY, pango::Weight::Medium),
                body,
                state: Cell::new(StepState::Waiting),
                part: Cell::default(),
                place: Spring::default(),
                top: Cell::default(),
                size: Spring::default(),
                sung: Spring::default(),
                light: Spring::default(),
            }
        });
        let _ = verses.imp().verses.set(list.collect());
        verses.imp().arrives.set(arrives);
        verses
    }

    fn verses(&self) -> &[Verse] {
        self.imp().verses.get().map_or(&[], Vec::as_slice)
    }

    /// Where the details of a step belong. They are only visible while it is sung.
    pub fn body(&self, step: usize) -> &gtk::Box {
        &self.verses()[step].body
    }

    /// How high the details of a step can be.
    pub fn room(&self) -> i32 {
        let title = self.verses().first().map_or(0, |verse| verse.title.pixel_size().1);
        self.height() - title - px(INNER)
    }

    /// What is known about a step: its state, how much of it is done, and a few words beside its title. Without a part
    /// the whole line is lit.
    pub fn tell(&self, step: usize, state: StepState, part: Option<f64>, note: &str) {
        let verse = &self.verses()[step];
        let part = match state {
            StepState::Waiting => 0.0,
            StepState::Active => part.unwrap_or(1.0),
            _ => 1.0,
        };
        let is_new = verse.state.replace(state) != state;
        let has_moved = (verse.part.replace(part) - part).abs() > 0.001;
        if verse.note.text() != note {
            verse.note.set_text(note);
            self.queue_draw();
        }
        if is_new {
            let word = match state {
                StepState::Waiting => "not begun",
                StepState::Active => "now",
                StepState::Done => "done",
                StepState::Skipped => "not needed",
                StepState::Failed => "failed",
            };
            let name = format!("{}, {word}", verse.title.text());
            verse.body.update_property(&[gtk::accessible::Property::Label(&name)]);
            let is_over = |verse: &Verse| matches!(verse.state.get(), StepState::Done | StepState::Skipped);
            let steps = &self.verses()[..self.verses().len() - 1];
            let next = steps.iter().position(|verse| !is_over(verse));
            // At the very end, what came out of it is the last line.
            let has_end = !self.verses()[steps.len()].title.text().is_empty();
            let last = if has_end { steps.len() } else { steps.len().saturating_sub(1) };
            self.imp().current.set(next.unwrap_or(last));
        }
        if is_new || has_moved {
            self.wake();
        }
    }

    /// The last line: what came out of the job.
    pub fn close(&self, text: &str) {
        let last = self.verses().len() - 1;
        let verse = &self.verses()[last];
        if verse.title.text() != text {
            verse.title.set_text(text);
            verse.part.set(1.0);
            verse.body.update_property(&[gtk::accessible::Property::Label(text)]);
            self.imp().current.set(last);
            self.wake();
        }
    }

    /// Where every line belongs at the end of all movement.
    fn goals(&self, width: i32, height: i32) -> Vec<f64> {
        let current = self.imp().current.get();
        let mut heights = self.imp().heights.borrow_mut();
        heights.clear();
        let mut places = Vec::new();
        let (mut at, mut own) = (0.0, 0.0);
        for (index, verse) in self.verses().iter().enumerate() {
            verse.title.set_width(width * pango::SCALE);
            let is_current = index == current;
            let title = f64::from(verse.title.pixel_size().1);
            let mut tall = 0;
            if is_current || verse.size.at() > 0.0 {
                let (least, wanted, ..) = verse.body.measure(gtk::Orientation::Vertical, width);
                // What does not fit is left to the content, because only that knows what matters.
                tall = wanted.min(height - title as i32 - px(INNER)).max(least);
            }
            heights.push(tall);
            places.push(at);
            if is_current {
                own = title + if tall > 0 { f64::from(px(INNER) + tall) } else { 0.0 };
            }
            at += f64::from(px(OUTER)) + if is_current { own } else { title * SMALL };
        }
        // The current one always stands at the same place, but its content must not run out at the bottom.
        let height = f64::from(height);
        let wanted = (height * PLACE).min(height - own).max(0.0).round();
        let before = places.get(current).copied().unwrap_or(0.0);
        places.iter().map(|place| place - before + wanted).collect()
    }

    fn wake(&self) {
        let own = self.imp();
        if !own.is_settled.get() || own.moves.replace(true) {
            return;
        }
        if !look().animations {
            own.moves.set(false);
            self.settle();
            self.queue_allocate();
            self.queue_draw();
            return;
        }
        motion::run(self, |verses, seconds| {
            let moves = verses.move_on(seconds);
            verses.imp().moves.set(moves);
            verses.queue_allocate();
            verses.queue_draw();
            moves
        });
    }

    fn light(&self, index: usize) -> f64 {
        match index.abs_diff(self.imp().current.get()) {
            0 => 1.0,
            far => (0.58 - far as f64 * 0.1).max(0.16),
        }
    }

    /// Puts every line where it belongs, without any movement.
    fn settle(&self) {
        let goals = self.goals(self.width(), self.height());
        let current = self.imp().current.get();
        for (index, (verse, goal)) in self.verses().iter().zip(goals).enumerate() {
            verse.place.jump(goal);
            verse.size.jump(f64::from(u8::from(index == current)));
            verse.light.jump(self.light(index));
            verse.sung.jump(verse.part.get());
        }
    }

    fn move_on(&self, seconds: f64) -> bool {
        let goals = self.goals(self.width(), self.height());
        let current = self.imp().current.get();
        let mut moves = false;
        for (index, (verse, goal)) in self.verses().iter().zip(goals).enumerate() {
            let far = index.abs_diff(current) as f64;
            // Lines further away follow a little later, like beads on a string.
            let pull = 170.0 / (1.0 + far * 0.3);
            for is_moving in [
                verse.place.step(goal, seconds, pull, 0.32),
                verse.size.step(f64::from(u8::from(index == current)), seconds, 190.0, 0.36),
                verse.light.step(self.light(index), seconds, 120.0, 0.0),
                verse.sung.step(verse.part.get(), seconds, 60.0, 0.0),
            ] {
                moves |= is_moving;
            }
        }
        moves
    }

    /// Lines that are thrown past each other push instead, starting from the one that is sung.
    fn push(&self) {
        let (verses, current) = (self.verses(), self.imp().current.get());
        let least = f64::from(px(4.0));
        verses.iter().for_each(|verse| verse.top.set(verse.place.at()));
        for pair in verses[..=current].windows(2).rev() {
            pair[0].top.set(pair[0].top.get().min(pair[1].top.get() - Self::title_height(&pair[0]) - least));
        }
        for pair in verses[current..].windows(2) {
            pair[1].top.set(pair[1].top.get().max(pair[0].top.get() + Self::title_height(&pair[0]) + least));
        }
    }

    fn title_height(verse: &Verse) -> f64 {
        f64::from(verse.title.pixel_size().1) * (SMALL + (1.0 - SMALL) * verse.size.at())
    }

    fn arrange(&self, width: i32, height: i32) {
        let own = self.imp();
        // Content can be higher than it was, so its size is asked for again.
        let goals = self.goals(width, height);
        if !own.is_settled.replace(true) {
            self.settle();
            if own.arrives.get() && look().animations {
                for (index, verse) in self.verses().iter().enumerate() {
                    verse.place.jump(verse.place.at() + f64::from(height) * (0.3 + 0.12 * index as f64));
                    verse.size.jump(0.0);
                    verse.light.jump(0.0);
                }
                self.wake();
            }
        } else if !own.moves.get()
            && self.verses().iter().zip(&goals).any(|(verse, goal)| (verse.place.at() - goal).abs() > 0.5)
        {
            self.wake();
        }
        self.push();
        for (verse, tall) in self.verses().iter().zip(own.heights.borrow().iter()) {
            let shown = verse.size.at();
            let is_visible = shown > 0.02 && *tall > 0;
            verse.body.set_child_visible(is_visible);
            if !is_visible {
                continue;
            }
            verse.body.set_opacity((shown * 1.6 - 0.6).clamp(0.0, 1.0));
            let top = verse.top.get() + Self::title_height(verse) + f64::from(px(INNER));
            // It folds out from its title. At rest it stands on whole pixels, so that text stays sharp.
            let is_still = (shown - 1.0).abs() < 0.001;
            let place = gsk::Transform::new()
                .translate(&graphene::Point::new(0.0, if is_still { top.round() } else { top } as f32));
            let place = if is_still { place } else { place.scale(1.0, (0.7 + 0.3 * shown) as f32) };
            let least = verse.body.measure(gtk::Orientation::Horizontal, -1).0;
            verse.body.allocate(width.max(least), *tall, -1, Some(place));
        }
    }

    /// Lines come and go softly, but the current one is never touched by that.
    fn soften(&self, snapshot: &gtk::Snapshot) {
        let (width, height) = (self.width() as f32, f64::from(self.height()));
        let current = self.imp().current.get();
        let Some(verse) = self.verses().get(current) else { return };
        let tall = self.imp().heights.borrow().get(current).copied().unwrap_or(0);
        let start = verse.top.get().max(0.0);
        let end = start + Self::title_height(verse) + f64::from(px(INNER) + tall);
        let top = (height * EDGE).min(start) / height;
        let bottom = (height * EDGE).min((height - end).max(0.0)) / height;
        let (clear, solid) = (gdk::RGBA::new(0.0, 0.0, 0.0, 0.0), gdk::RGBA::BLACK);
        let edge = |is_soft: bool| if is_soft { clear } else { solid };
        let stops = [
            gsk::ColorStop::new(0.0, edge(top > 0.0)),
            gsk::ColorStop::new(top as f32, solid),
            gsk::ColorStop::new((1.0 - bottom) as f32, solid),
            gsk::ColorStop::new(1.0, edge(bottom > 0.0)),
        ];
        let whole = graphene::Rect::new(0.0, 0.0, width, height as f32);
        let (from, to) = (graphene::Point::zero(), graphene::Point::new(0.0, height as f32));
        snapshot.append_linear_gradient(&whole, &from, &to, &stops);
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        if self.height() == 0 {
            return;
        }
        snapshot.push_mask(gsk::MaskMode::Alpha);
        self.soften(snapshot);
        snapshot.pop();
        for verse in self.verses() {
            self.write(verse, snapshot);
        }
        for (index, verse) in
            self.verses().iter().enumerate().filter(|(_, verse)| verse.body.is_child_visible())
        {
            // The details open and close like a curtain: only as far as the next line has made room for them.
            let next = self.verses().get(index + 1).filter(|next| !next.title.text().is_empty());
            let end = next.map_or(self.height() as f64, |next| next.top.get() - f64::from(px(OUTER)) / 3.0);
            let start = verse.top.get() + Self::title_height(verse);
            let room =
                graphene::Rect::new(0.0, start as f32, self.width() as f32, (end - start).max(0.0) as f32);
            snapshot.push_clip(&room);
            self.snapshot_child(&verse.body, snapshot);
            snapshot.pop();
        }
        snapshot.pop();
    }

    fn write(&self, verse: &Verse, snapshot: &gtk::Snapshot) {
        let palette = &look().palette;
        let line = |x: f32, y: f32| graphene::Point::new(x, y);
        let light = verse.light.at().clamp(0.0, 1.0) as f32;
        let scale = (SMALL + (1.0 - SMALL) * verse.size.at()) as f32;
        let (wide, tall) = verse.title.pixel_size();
        let place = verse.top.get() as f32;
        if place > self.height() as f32 || place + (tall as f32) * scale < 0.0 {
            return;
        }
        snapshot.save();
        snapshot.translate(&line(0.0, place));
        snapshot.save();
        snapshot.scale(scale, scale);
        let is_failed = verse.state.get() == StepState::Failed;
        let color = if is_failed { palette.error } else { palette.on_surface };
        // The part that is not sung yet is dim, and the edge between them is soft.
        let sung = verse.sung.at().clamp(0.0, 1.0) as f32;
        let sung = if verse.state.get() == StepState::Active { sung } else { 1.0 };
        snapshot.append_layout(&verse.title, &color.rgba(light * if sung < 1.0 { 0.36 } else { 1.0 }));
        if sung > 0.0 && sung < 1.0 {
            let area = graphene::Rect::new(0.0, 0.0, wide as f32, tall as f32);
            let soft = 0.14;
            let edge = sung * (1.0 + soft);
            snapshot.push_mask(gsk::MaskMode::Alpha);
            let stops = [
                gsk::ColorStop::new((edge - soft).clamp(0.0, 1.0), gdk::RGBA::BLACK),
                gsk::ColorStop::new(edge.clamp(0.001, 1.0), gdk::RGBA::new(0.0, 0.0, 0.0, 0.0)),
            ];
            snapshot.append_linear_gradient(&area, &line(0.0, 0.0), &line(wide as f32, 0.0), &stops);
            snapshot.pop();
            snapshot.append_layout(&verse.title, &color.rgba(light));
            snapshot.pop();
        }
        snapshot.restore();
        // On the same line as the title, as far as there is room.
        let base = |layout: &pango::Layout| layout.baseline() as f32 / pango::SCALE as f32;
        let start = (wide as f32 * scale + pxf(NOTE)).round();
        let left = self.width() as f32 - start;
        if left > pxf(48.0) && !verse.note.text().is_empty() {
            verse.note.set_width(left as i32 * pango::SCALE);
            snapshot.translate(&line(start, (base(&verse.title) * scale - base(&verse.note)).round()));
            snapshot.append_layout(&verse.note, &palette.on_surface_variant.rgba(light.sqrt()));
        }
        snapshot.restore();
    }
}
