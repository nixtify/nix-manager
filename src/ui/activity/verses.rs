//! The steps of a job like the lines of a song, one below the other: those that are over stand small at the top with
//! what came out of them, the one that is sung now is large with everything about it below, and the next ones wait at
//! the bottom.

use std::{
    cell::{Cell, OnceCell, RefCell},
    iter::successors,
};

use gtk::{Orientation, gdk, glib, graphene, gsk, pango, prelude::*, subclass::prelude::*};

use super::{
    super::{
        look, motion,
        motion::{Motor, Spring},
        style::BODY,
        widgets::{column, px, pxf},
    },
    arrival::{Entrance, Exit},
    pen::moved,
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

/// How the content of a step comes: after this time, from so far below, its parts one after another.
const COMES: f64 = 0.19;
const DOWN: f64 = 40.0;
const TURN: f64 = 0.07;
/// A part that comes later waits until the lines below have made room for it.
const LATER: f64 = 0.12;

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
    /// Seconds since it began to come.
    passed: Cell<f64>,
    exit: RefCell<Option<Exit>>,
    /// Its parts, as far as they are visible.
    parts: RefCell<Vec<Option<Entrance>>>,
    is_still: Cell<bool>,
}

impl Presence {
    fn is_visible(&self) -> bool {
        self.is_here.get() || self.exit.borrow().is_some()
    }

    /// What was still on its way in leaves with as much light as it had.
    fn turn(&self, is_here: bool) {
        if self.is_here.replace(is_here) == is_here {
            return;
        }
        if is_here {
            self.begin();
        } else {
            self.exit.replace(Some(Exit::default()));
            self.is_still.set(false);
        }
    }

    fn begin(&self) {
        self.passed.set(0.0);
        self.exit.take();
        self.parts.borrow_mut().clear();
        self.is_still.set(false);
    }

    fn settle(&self) {
        self.exit.take();
        self.parts.borrow().iter().flatten().for_each(Entrance::end);
        self.is_still.set(true);
    }

    /// Whether everything in it stands in its place.
    fn stands(&self) -> bool {
        self.is_here.get() && self.is_still.get()
    }

    /// Looks which parts can be seen, and says whether there is a new one that has to come in.
    fn count(&self, visible: &[bool]) -> bool {
        let mut parts = self.parts.borrow_mut();
        parts.resize_with(visible.len(), || None);
        let later = if self.passed.get() > COMES { LATER } else { 0.0 };
        let mut turn = 0;
        for (part, _) in
            parts.iter_mut().zip(visible).filter(|(part, is_visible)| part.is_some() != **is_visible)
        {
            *part = part.is_none().then(|| Entrance::after(later + TURN * f64::from(turn)));
            turn += i32::from(part.is_some());
        }
        if turn > 0 {
            self.is_still.set(false);
        }
        turn > 0
    }

    /// It only comes once there `is_room`, because its title may still be on the way through its place.
    fn step(&self, seconds: f64, is_room: bool) -> bool {
        if self.is_still.get() {
            return false;
        }
        let moves = if self.is_here.get() {
            let before = self.passed.get();
            let passed = if is_room { before + seconds } else { (before + seconds).min(COMES) };
            self.passed.set(passed);
            // Its parts begin when this time is over.
            let own = (passed - before.max(COMES)).max(0.0);
            let parts = self.parts.borrow();
            parts.iter().flatten().fold(passed <= COMES, |moves, part| part.step(own) | moves)
        } else {
            let goes = self.exit.borrow().as_ref().is_some_and(|exit| exit.step(seconds));
            if !goes {
                self.exit.take();
            }
            goes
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
        /// Whether every line has a place already, and in which height.
        pub(super) is_settled: Cell<bool>,
        pub(super) height: Cell<i32>,
        pub(super) moves: Cell<bool>,
        pub(super) motor: OnceCell<Motor<super::Verses>>,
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
        let _ = verses.imp().motor.set(Motor::new(&verses, |verses, seconds| {
            // Until the first allocation, nothing has a place that it could go to.
            let moves = verses.imp().is_settled.get() && verses.move_on(seconds);
            verses.imp().moves.set(moves);
            moves
        }));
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
            presence.begin();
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
        if motion::may_play(self) {
            own.motor.get().inspect(|motor| motor.wake());
        } else {
            own.moves.set(false);
            self.settle();
            self.queue_allocate();
            self.queue_draw();
        }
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
            let was_visible = verse.presence.is_visible();
            for is_moving in [
                verse.place.step(place, seconds, 190.0, 0.16),
                verse.size.step(f64::from(u8::from(index == current)), seconds, 190.0, 0.2),
                verse.light.step(self.light(index, goal.is_some()), seconds, 120.0, 0.0),
                verse.sung.step(verse.part.get(), seconds, 60.0, 0.0),
                verse.presence.step(seconds, is_room),
            ] {
                moves |= is_moving;
            }
            if was_visible && !verse.presence.is_visible() {
                // What has left is not needed any more.
                self.queue_allocate();
            }
        }
        self.queue_draw();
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
        let has_other_height = own.height.replace(height) != height;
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
        let presence = &self.verses()[own.current.get()].presence;
        let is_first = !own.is_settled.replace(true);
        if is_first {
            let is_new = self.verses().iter().all(|verse| verse.light.at() == 0.0);
            self.settle();
            if is_new {
                presence.begin();
            }
        }
        let visible: Vec<bool> =
            children(self.body(own.current.get())).map(|part| part.is_visible()).collect();
        let has_new = presence.count(&visible);
        let is_right =
            |(verse, goal): (&Verse, &Option<f64>)| goal.is_none_or(|goal| verse.place.at() == goal);
        if !is_first && has_other_height && !own.moves.get() && !has_new {
            // The window has another height. Nothing springs because of that.
            self.settle();
        } else if has_new || !self.verses().iter().zip(&goals).all(is_right) {
            // The details of the step need more or less room than before, and the lines below follow.
            self.wake();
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
        if presence.stands() {
            return self.snapshot_child(&verse.body, snapshot);
        }
        let (unit, exit) = (f64::from(pxf(1.0)), presence.exit.borrow());
        let (up, left) = exit.as_ref().map_or((0.0, 1.0), |exit| (exit.up(), exit.light()));
        for (child, part) in children(&verse.body).zip(presence.parts.borrow().iter()) {
            let Some(part) = part else { continue };
            let top = f64::from(verse.area.get().0) + (part.away() * DOWN - up) * unit;
            moved(self, snapshot, (0.0, top), part.light() * left, |snapshot| {
                verse.body.snapshot_child(&child, snapshot);
            });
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
        assert!(presence.count(&[true, false, true]));
        let away = |part: usize| presence.parts.borrow()[part].as_ref().map(Entrance::away);
        assert!(presence.step(COMES + 0.01, false));
        assert_eq!((away(0), away(1), away(2)), (Some(1.0), None, Some(1.0)));
        presence.step(0.02, true);
        assert!(away(0) < Some(1.0) && away(2) == Some(1.0));
        while presence.step(0.02, true) {}
        assert!(presence.stands() && (away(0), away(2)) == (Some(0.0), Some(0.0)));
        // Nothing is new, and then something is that has to come in on its own.
        assert!(!presence.count(&[true, false, true]) && presence.count(&[true, true, true]));
        assert!(!presence.stands() && presence.step(LATER / 2.0, true));
        assert_eq!((away(0), away(1)), (Some(0.0), Some(1.0)));
        while presence.step(0.02, true) {}
        assert_eq!(away(1), Some(0.0));
        presence.turn(false);
        assert!(presence.is_visible() && presence.step(0.05, false));
        assert!(!presence.step(9.0, false) && !presence.is_visible());
    }

    #[test]
    fn what_never_came_does_not_shine_when_it_leaves() {
        let presence = Presence::default();
        assert!(!presence.is_visible());
        presence.turn(true);
        presence.count(&[true]);
        presence.step(COMES / 2.0, true);
        presence.turn(false);
        assert!(presence.is_visible() && presence.step(0.05, true));
        assert_eq!(presence.parts.borrow()[0].as_ref().map(Entrance::light), Some(0.0));
        presence.turn(true);
        presence.count(&[true, true]);
        presence.settle();
        assert!(presence.stands() && !presence.step(0.1, true));
    }

    #[test]
    fn the_title_fits_its_width() {
        assert_eq!(
            [900, 560, 500, 420, 100].map(|width| Form::of(width).large),
            [38.0, 38.0, 33.0, 29.0, 26.0]
        );
    }
}
