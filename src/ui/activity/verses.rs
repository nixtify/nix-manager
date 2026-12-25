//! The steps of a job like the lines of a song, one below the other: those that are over stand small at the top with
//! what came out of them, the one that is sung now is large with everything about it below, and the next ones wait at
//! the bottom.

use std::{
    cell::{Cell, OnceCell, RefCell},
    iter::successors,
};

use gtk::{Orientation, gdk, glib, graphene, gsk, pango, prelude::*, subclass::prelude::*};

use super::super::{
    look, motion,
    motion::Spring,
    style::BODY,
    widgets::{column, px, pxf},
};
use crate::engine::live::StepState;

/// How the lines look from a certain width on: their height, and the size of letters in the large one and in the others.
const FORMS: [(f32, Form); 4] = [
    (560.0, Form { row: 38.0, large: 38.0, small: 21.0 }),
    (460.0, Form { row: 34.0, large: 33.0, small: 19.0 }),
    (400.0, Form { row: 30.0, large: 29.0, small: 18.0 }),
    (0.0, Form { row: 27.0, large: 26.0, small: 16.0 }),
];
/// Below the large title, and above the next line.
const INNER: f32 = 14.0;
const OUTER: f32 = 14.0;
/// Between a title and what stands beside it.
const NOTE: f32 = 16.0;
/// What is below a title keeps this much room. Lines that are still to come make way for it.
const LEAST: f32 = 240.0;
/// How soft the edge of the light on a title is, as a part of its width.
const SOFT: f32 = 0.14;

/// What a title is made of while it is not sung yet, and the light of lines that are over, of those that are to come, and
/// of the words beside them.
const UNSUNG: f32 = 0.34;
const PAST: f64 = 0.6;
const COMING: f64 = 0.38;
const BESIDE: f32 = 0.7;

/// How the content of a step leaves: in this time, and so far up.
const LEAVES: f64 = 0.16;
const UP: f64 = 14.0;
/// How it comes: after this time, from so far below, its parts one after another.
const COMES: f64 = 0.19;
const DOWN: f64 = 46.0;
const TURN: f64 = 0.07;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Form {
    row: f32,
    large: f32,
    small: f32,
}

impl Form {
    fn of(width: i32) -> Self {
        FORMS.into_iter().find(|(from, _)| width as f32 >= pxf(*from)).map_or(FORMS[3].1, |(_, form)| form)
    }

    fn row(self) -> f64 {
        f64::from(px(self.row))
    }

    /// Height of the large line.
    fn head(self) -> f64 {
        f64::from(px(self.large * 1.3))
    }

    /// How much smaller the letters of the others are.
    fn scale(self) -> f64 {
        f64::from(self.small / self.large)
    }
}

/// How far the content of a step has come, or gone.
#[derive(Default)]
struct Presence {
    is_here: Cell<bool>,
    /// Seconds since it began to come or to go.
    passed: Cell<f64>,
    /// Its parts, with how much light each of them had so far.
    parts: RefCell<Vec<(Spring, f64)>>,
    is_still: Cell<bool>,
}

impl Presence {
    fn is_visible(&self) -> bool {
        self.is_here.get() || self.passed.get() < LEAVES
    }

    fn turn(&self, is_here: bool) {
        if self.is_here.replace(is_here) != is_here {
            self.passed.set(0.0);
            self.parts.borrow_mut().clear();
            self.is_still.set(false);
        }
    }

    fn settle(&self) {
        self.passed.set(f64::MAX);
        self.is_still.set(true);
    }

    /// It only comes once there `is_room`, because its title may still be on the way through its place.
    fn step(&self, count: usize, seconds: f64, is_room: bool) -> bool {
        if self.is_still.get() {
            return false;
        }
        let passed = self.passed.get() + seconds;
        let passed = if self.is_here.get() && !is_room { passed.min(COMES) } else { passed };
        self.passed.set(passed);
        let moves = if self.is_here.get() {
            let mut parts = self.parts.borrow_mut();
            parts.resize_with(count, Default::default);
            let mut moves = false;
            for (at, (spring, light)) in parts.iter_mut().enumerate() {
                moves |= passed <= COMES + TURN * at as f64 || spring.step(1.0, seconds, 170.0, 0.28);
                *light = spring.at().clamp(*light, 1.0);
            }
            moves
        } else {
            passed < LEAVES
        };
        self.is_still.set(!moves);
        moves
    }
}

struct Verse {
    title: pango::Layout,
    note: pango::Layout,
    /// Only the last part of the note, for a line without room for all of it.
    brief: pango::Layout,
    body: gtk::Box,
    /// Where the body is, from the top, and how tall.
    area: Cell<(i32, i32)>,
    presence: Presence,
    state: Cell<StepState>,
    /// How much of the line is sung already.
    part: Cell<f64>,
    /// The middle of the line, from the top.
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
        pub(super) form: Cell<Form>,
        /// How tall the details of the current step are, if they do not take all the room there is. The next lines
        /// follow right below them.
        pub(super) wanted: Cell<Option<i32>>,
        /// Whether every line has a place already.
        pub(super) is_settled: Cell<bool>,
        pub(super) moves: Cell<bool>,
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
        fn measure(&self, orientation: Orientation, _: i32) -> (i32, i32, i32, i32) {
            match orientation {
                Orientation::Horizontal => (px(200.0), px(520.0), -1, -1),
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
    /// One line for each title, and one for what comes after them: another step that waits for somebody, or the result.
    pub fn new(titles: &[&str], next: &str) -> Self {
        let verses: Self = glib::Object::new();
        verses.set_overflow(gtk::Overflow::Hidden);
        let line = |text: &str| {
            let layout = verses.create_pango_layout(Some(text));
            layout.set_ellipsize(pango::EllipsizeMode::End);
            layout.set_single_paragraph_mode(true);
            layout
        };
        let list = titles.iter().chain([&next]).map(|title| {
            let body = column(18.0);
            body.set_parent(&verses);
            body.set_child_visible(false);
            body.set_accessible_role(gtk::AccessibleRole::ListItem);
            Verse {
                title: line(title),
                note: line(""),
                brief: line(""),
                body,
                area: Cell::default(),
                presence: Presence::default(),
                state: Cell::new(StepState::Waiting),
                part: Cell::default(),
                place: Spring::default(),
                size: Spring::default(),
                sung: Spring::default(),
                light: Spring::default(),
            }
        });
        let _ = verses.imp().verses.set(list.collect());
        verses
    }

    fn font(&self, size: f32, weight: pango::Weight) -> pango::FontDescription {
        let mut font = self.pango_context().font_description().unwrap_or_default();
        font.set_absolute_size(f64::from(pxf(size)).round() * f64::from(pango::SCALE));
        font.set_weight(weight);
        font
    }

    fn verses(&self) -> &[Verse] {
        self.imp().verses.get().map_or(&[], Vec::as_slice)
    }

    /// Where the details of a step belong. They are only visible while it is sung.
    pub fn body(&self, step: usize) -> &gtk::Box {
        &self.verses()[step].body
    }

    /// What is known about a step: its state, how much of it is done, and a few words beside its title. Without a part
    /// the whole line is lit.
    pub fn tell(&self, step: usize, state: StepState, part: Option<f64>, note: &str) {
        let verse = &self.verses()[step];
        verse.part.set(match state {
            StepState::Waiting => 0.0,
            StepState::Active => part.unwrap_or(1.0),
            _ => 1.0,
        });
        if verse.note.text() != note {
            verse.note.set_text(note);
            verse.brief.set_text(note.rsplit(", ").next().unwrap_or(note));
            self.queue_draw();
        }
        let before = verse.state.replace(state);
        if before != state {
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
            // Between the end of the job and the last line, its last step stays.
            let steps = self.verses().len() - 1;
            let next = self.verses()[..steps].iter().position(|verse| !is_over(verse));
            self.go_to(next.unwrap_or(steps.saturating_sub(1)));
        }
        // A light that moves by a pixel needs no spring, and a job of an hour no pictures in between.
        let away = (verse.part.get() - verse.sung.at()).abs();
        if away == 0.0 {
            return;
        }
        if away * f64::from(verse.title.pixel_size().0) < f64::from(pxf(3.0)) && !self.imp().moves.get() {
            verse.sung.jump(verse.part.get());
            self.queue_draw();
        } else {
            self.wake();
        }
    }

    /// Lets the details of a step come in once more, because they are about something else now.
    pub fn renew(&self, step: usize) {
        let presence = &self.verses()[step].presence;
        if presence.is_here.get() {
            presence.turn(false);
            presence.turn(true);
            self.queue_allocate();
            self.wake();
        }
    }

    /// The last line: what came out of the job.
    pub fn close(&self, text: &str) {
        let last = self.verses().len() - 1;
        let verse = &self.verses()[last];
        if verse.title.text() != text || self.imp().current.get() != last {
            verse.title.set_text(text);
            verse.part.set(1.0);
            verse.state.set(StepState::Done);
            verse.body.update_property(&[gtk::accessible::Property::Label(text)]);
            self.go_to(last);
        }
    }

    fn go_to(&self, current: usize) {
        self.imp().current.set(current);
        for (index, verse) in self.verses().iter().enumerate() {
            verse.presence.turn(index == current);
        }
        self.queue_allocate();
        self.wake();
    }

    /// Where the details of a step begin while it runs.
    pub fn above(&self, step: usize) -> i32 {
        let form = self.imp().form.get();
        (form.row() * step as f64 + form.head()) as i32 + px(INNER)
    }

    /// The middle of every line, and the place for the content of the one that is sung.
    fn goals(&self, height: i32) -> (Vec<Option<f64>>, (i32, i32)) {
        let (form, current) = (self.imp().form.get(), self.imp().current.get());
        let (row, height) = (form.row(), f64::from(height));
        let count =
            self.verses().iter().filter(|verse| !verse.title.text().is_empty()).count().max(current + 1);
        let top = f64::from(self.above(current));
        let spare = ((height - top - f64::from(px(LEAST + OUTER))) / row).max(0.0) as usize;
        let coming = (count - 1 - current).min(spare);
        let outer = f64::from(px(OUTER));
        let end = height - if coming > 0 { row * coming as f64 + outer } else { 0.0 };
        let end = self.imp().wanted.get().map_or(end, |wanted| end.min(top + f64::from(wanted)));
        let place = |index: usize| match index {
            _ if index < current => Some(row * (index as f64 + 0.5)),
            _ if index == current => Some(row * current as f64 + form.head() / 2.0),
            _ if index <= current + coming => Some(end + outer + row * ((index - current) as f64 - 0.5)),
            _ => None,
        };
        ((0..self.verses().len()).map(place).collect(), (top as i32, (end - top).max(0.0) as i32))
    }

    fn light(&self, index: usize, is_shown: bool) -> f64 {
        match index.cmp(&self.imp().current.get()) {
            _ if !is_shown => 0.0,
            std::cmp::Ordering::Less => PAST,
            std::cmp::Ordering::Equal => 1.0,
            std::cmp::Ordering::Greater => COMING,
        }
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
            verses.queue_draw();
            if !moves {
                // What has left is not needed any more.
                verses.queue_allocate();
            }
            moves
        });
    }

    /// Puts every line where it belongs, without any movement.
    fn settle(&self) {
        let (goals, _) = self.goals(self.height());
        let current = self.imp().current.get();
        for (index, (verse, goal)) in self.verses().iter().zip(goals).enumerate() {
            verse.place.jump(goal.unwrap_or(f64::from(self.height())));
            verse.size.jump(f64::from(u8::from(index == current)));
            verse.light.jump(self.light(index, goal.is_some()));
            verse.sung.jump(verse.part.get());
            verse.presence.settle();
        }
    }

    fn move_on(&self, seconds: f64) -> bool {
        let (goals, _) = self.goals(self.height());
        let current = self.imp().current.get();
        let mut moves = false;
        for (index, (verse, goal)) in self.verses().iter().zip(goals).enumerate() {
            let place = goal.unwrap_or(f64::from(self.height()));
            let is_room = verse.place.is_near(place, f64::from(px(INNER)));
            for is_moving in [
                verse.place.step(place, seconds, 190.0, 0.16),
                verse.size.step(f64::from(u8::from(index == current)), seconds, 190.0, 0.2),
                verse.light.step(self.light(index, goal.is_some()), seconds, 120.0, 0.0),
                verse.sung.step(verse.part.get(), seconds, 60.0, 0.0),
                verse.presence.step(children(&verse.body).count(), seconds, is_room),
            ] {
                moves |= is_moving;
            }
        }
        moves
    }

    fn arrange(&self, width: i32, height: i32) {
        let own = self.imp();
        let form = Form::of(width);
        if own.form.replace(form) != form {
            let title = self.font(form.large, pango::Weight::Ultrabold);
            let note = self.font(BODY, pango::Weight::Medium);
            for verse in self.verses() {
                verse.title.set_font_description(Some(&title));
                verse.note.set_font_description(Some(&note));
                verse.brief.set_font_description(Some(&note));
            }
            own.is_settled.set(false);
        }
        if let Some(verse) = self.verses().get(own.current.get()) {
            let is_full = verse.body.compute_expand(Orientation::Vertical);
            own.wanted.set((!is_full).then(|| verse.body.measure(Orientation::Vertical, width).1));
        }
        let (goals, area) = self.goals(height);
        for (index, verse) in self.verses().iter().enumerate() {
            verse.title.set_width(width * pango::SCALE);
            if index == own.current.get() {
                verse.area.set(area);
            }
            let is_visible = verse.presence.is_visible();
            verse.body.set_child_visible(is_visible);
            if is_visible {
                let (top, tall) = verse.area.get();
                let least = verse.body.measure(Orientation::Horizontal, -1).0;
                let needed = verse.body.measure(Orientation::Vertical, width.max(least)).0;
                let place = gsk::Transform::new().translate(&graphene::Point::new(0.0, top as f32));
                verse.body.allocate(width.max(least), tall.max(needed), -1, Some(place));
            }
        }
        if !own.is_settled.replace(true) {
            let is_new = self.verses().iter().all(|verse| verse.light.at() == 0.0);
            self.settle();
            if is_new && look().animations {
                let verse = &self.verses()[own.current.get()];
                verse.presence.passed.set(0.0);
                verse.presence.is_still.set(false);
                self.wake();
            }
        } else if !own.moves.get() {
            let is_right =
                |(verse, goal): (&Verse, &Option<f64>)| goal.is_none_or(|goal| verse.place.at() == goal);
            if !self.verses().iter().zip(&goals).all(is_right) {
                // The window has another height. Nothing springs because of that.
                self.settle();
            }
        }
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        if self.height() == 0 {
            return;
        }
        let form = self.imp().form.get();
        for verse in self.verses() {
            self.write(verse, form, snapshot);
        }
        for verse in self.verses().iter().filter(|verse| verse.body.is_child_visible()) {
            self.show(verse, snapshot);
        }
    }

    /// Draws the content of a step, wherever it is on its way.
    fn show(&self, verse: &Verse, snapshot: &gtk::Snapshot) {
        let presence = &verse.presence;
        if presence.is_still.get() && presence.is_here.get() {
            self.snapshot_child(&verse.body, snapshot);
            return;
        }
        let move_by =
            |far: f64| graphene::Point::new(0.0, motion::whole(self, f64::from(pxf(1.0)) * far) as f32);
        if !presence.is_here.get() {
            let gone = (presence.passed.get() / LEAVES).min(1.0);
            snapshot.save();
            snapshot.translate(&move_by(-UP * gone));
            snapshot.push_opacity(1.0 - gone);
            self.snapshot_child(&verse.body, snapshot);
            snapshot.pop();
            snapshot.restore();
            return;
        }
        for (child, (spring, light)) in children(&verse.body).zip(presence.parts.borrow().iter()) {
            snapshot.save();
            snapshot.translate(&graphene::Point::new(0.0, verse.area.get().0 as f32));
            snapshot.translate(&move_by(DOWN * (1.0 - spring.at())));
            if *light < 1.0 {
                snapshot.push_opacity(*light);
                verse.body.snapshot_child(&child, snapshot);
                snapshot.pop();
            } else {
                verse.body.snapshot_child(&child, snapshot);
            }
            snapshot.restore();
        }
    }

    fn write(&self, verse: &Verse, form: Form, snapshot: &gtk::Snapshot) {
        let palette = &look().palette;
        let line = |x: f32, y: f32| graphene::Point::new(x, y);
        let light = verse.light.at().clamp(0.0, 1.0) as f32;
        let size = verse.size.at();
        let scale = (form.scale() + (1.0 - form.scale()) * size) as f32;
        let (wide, tall) = verse.title.pixel_size();
        let top = motion::whole(self, verse.place.at() - f64::from(tall as f32 * scale) / 2.0) as f32;
        if light <= 0.0 || wide == 0 {
            return;
        }
        snapshot.save();
        snapshot.translate(&line(0.0, top));
        snapshot.save();
        snapshot.scale(scale, scale);
        let is_failed = verse.state.get() == StepState::Failed;
        let color = if is_failed { palette.error } else { palette.on_surface };
        // The part that is not sung yet is dim, and the edge between them is soft.
        let is_active = verse.state.get() == StepState::Active;
        let sung = if is_active { verse.sung.at().clamp(0.0, 1.0) as f32 } else { 1.0 };
        snapshot.append_layout(&verse.title, &color.rgba(light * if sung < 1.0 { UNSUNG } else { 1.0 }));
        if sung > 0.0 && sung < 1.0 {
            let area = graphene::Rect::new(0.0, 0.0, wide as f32, tall as f32);
            let edge = sung * (1.0 + SOFT);
            snapshot.push_mask(gsk::MaskMode::Alpha);
            let stops = [
                gsk::ColorStop::new((edge - SOFT).clamp(0.0, 1.0), gdk::RGBA::BLACK),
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
        let start = (wide as f32 * scale).round() + px(NOTE) as f32;
        let fits = |note: &&pango::Layout| start + note.pixel_size().0 as f32 <= self.width() as f32;
        if let Some(note) = [&verse.note, &verse.brief].into_iter().find(fits) {
            snapshot.translate(&line(start, (base(&verse.title) * scale - base(note)).round()));
            let color = palette.on_surface_variant;
            snapshot.append_layout(note, &color.rgba(light.max(BESIDE * light.ceil())));
        }
        snapshot.restore();
    }
}

fn children(body: &gtk::Box) -> impl Iterator<Item = gtk::Widget> {
    successors(body.first_child(), WidgetExt::next_sibling)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_comes_one_after_another() {
        let presence = Presence::default();
        presence.turn(true);
        assert!(presence.step(2, COMES + 0.01, false));
        assert_eq!(presence.parts.borrow()[0].0.at(), 0.0);
        presence.step(2, 0.01, true);
        assert!(presence.parts.borrow()[0].0.at() > 0.0);
        assert_eq!(presence.parts.borrow()[1].0.at(), 0.0);
        while presence.step(2, 0.02, true) {}
        assert!(presence.parts.borrow().iter().all(|(spring, light)| (spring.at(), *light) == (1.0, 1.0)));
        presence.turn(false);
        assert!(presence.is_visible() && presence.step(2, LEAVES / 2.0, false));
        assert!(!presence.step(2, LEAVES, false) && !presence.is_visible());
    }

    #[test]
    fn the_title_fits_its_width() {
        assert_eq!(
            [900, 560, 500, 420, 100].map(|width| Form::of(width).large),
            [38.0, 38.0, 33.0, 29.0, 26.0]
        );
    }
}
