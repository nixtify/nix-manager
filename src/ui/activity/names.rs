//! Names with a few words about each of them, in as many rows as there is room for. New ones fly in one after another
//! with letters that look for their place, and all others glide to where they belong then.

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::VecDeque,
    time::{Duration, Instant},
};

use gtk::{Orientation, glib, graphene, prelude::*, subclass::prelude::*};

use super::{
    super::{
        look, motion,
        motion::Motor,
        widgets::{px, pxf},
    },
    arrival::{DOWN, Turns},
    flow::Calm,
    pen::{Ghost, Pen, Size, moved, picture},
    row::{BESIDE, Form, LINE, Row, Sheet},
};

pub use super::row::Entry;

/// So many rows a stack remembers, for the case that it gets taller.
const KEPT: usize = 60;
/// Between two rows that come in. In a stack all others move because of each of them, so that has more time.
const TURN: Duration = Duration::from_millis(60);
const PUSH: Duration = Duration::from_millis(480);
/// Of something that goes on much faster than anybody can read, this is enough.
const GLANCE: Duration = Duration::from_millis(300);
/// A row that takes the place of another one waits until that is nearly gone, in seconds.
const AFTER: f64 = 0.1;
/// A row that comes in between others waits until they have made room for it.
const ROOM: f64 = 0.16;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Names {
        pub(super) form: Cell<Form>,
        /// It wants exactly so many rows. Otherwise it takes the room there is.
        pub(super) wants: Cell<Option<usize>>,
        /// Names that a table makes room for before they come.
        pub(super) expected: RefCell<Vec<&'static str>>,
        pub(super) rows: RefCell<Vec<Row>>,
        /// What will come in, and when.
        pub(super) coming: RefCell<VecDeque<(Instant, Entry)>>,
        pub(super) turns: OnceCell<RefCell<Turns>>,
        pub(super) ghosts: RefCell<Vec<Ghost>>,
        /// The row that is taken next, once all of them are taken.
        pub(super) next: Cell<usize>,
        /// The width that the rows were written for, and that of the names in a table.
        pub(super) written_for: Cell<(f32, f32)>,
        pub(super) calm: Calm,
        pub(super) pen: OnceCell<Pen>,
        pub(super) motor: OnceCell<Motor<super::Names>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Names {
        const NAME: &'static str = "NixManagerNames";
        type Type = super::Names;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("names");
            class.set_accessible_role(gtk::AccessibleRole::List);
        }
    }

    impl ObjectImpl for Names {
        fn constructed(&self) {
            self.parent_constructed();
            let _ = self.motor.set(Motor::new(&*self.obj(), super::Names::move_on));
        }
    }

    impl WidgetImpl for Names {
        fn measure(&self, orientation: Orientation, _: i32) -> (i32, i32, i32, i32) {
            let rows = |count: usize| px(LINE) * count as i32;
            match (orientation, self.wants.get()) {
                (Orientation::Horizontal, _) => (0, px(300.0), -1, -1),
                (_, Some(count)) => (rows(count), rows(count), -1, -1),
                _ => (rows(1), rows(6), -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().draw(snapshot);
        }
    }
}

glib::wrapper! {
    pub struct Names(ObjectSubclass<imp::Names>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Names {
    fn with(form: Form, pause: Duration) -> Self {
        let names: Self = glib::Object::builder().property("hexpand", true).property("vexpand", true).build();
        names.add_css_class("content");
        let own = names.imp();
        own.form.set(form);
        let _ = own.turns.set(RefCell::new(Turns::new(pause)));
        names
    }

    pub fn list() -> Self {
        Self::with(Form::List, TURN)
    }

    /// A list of which nobody will read everything.
    pub fn stream() -> Self {
        Self::with(Form::List, GLANCE)
    }

    pub fn plain() -> Self {
        Self::with(Form::Plain, TURN)
    }

    /// The details begin where they do not have to move when one of these names comes.
    pub fn table(expected: impl IntoIterator<Item = &'static str>) -> Self {
        let names = Self::with(Form::Table, TURN);
        names.imp().expected.borrow_mut().extend(expected);
        names
    }

    pub fn stack() -> Self {
        Self::with(Form::Stack, PUSH)
    }

    /// Asks for exactly so many rows from now on. Before that, it takes the room there is.
    pub fn set_rows(&self, rows: usize) {
        if self.imp().wants.replace(Some(rows)) != Some(rows) {
            self.set_vexpand(false);
            self.queue_resize();
        }
    }

    /// How many rows there is room for.
    pub fn room(&self) -> usize {
        (self.height() / px(LINE)).max(1) as usize
    }

    pub fn has_any(&self) -> bool {
        !self.imp().rows.borrow().is_empty() || !self.imp().coming.borrow().is_empty()
    }

    /// How many can still be brought in without any hurry.
    pub fn free(&self) -> usize {
        self.turns().borrow().room(Instant::now())
    }

    fn turns(&self) -> &RefCell<Turns> {
        self.imp().turns.get().expect("every form has a rhythm")
    }

    /// Shows these from the top. If there are too many of them, the last row says how many are left.
    pub fn show(&self, entries: Vec<Entry>) {
        let own = self.imp();
        let (now, plays) = (Instant::now(), motion::may_play(self));
        let is_same = {
            let rows = own.rows.borrow();
            rows.len() == entries.len() && rows.iter().zip(&entries).all(|(row, entry)| row.entry == *entry)
        };
        if is_same || !plays && self.has_any() && !own.calm.is_due(now) {
            return;
        }
        let mut before = own.rows.take();
        let known = pair(&mut before, &entries, own.form.get());
        let count = known.iter().filter(|row| row.is_none()).count();
        let mut moments = self.turns().borrow_mut().give(count, now);
        // Whoever comes in between others waits until they have made room.
        let last = known.iter().rposition(Option::is_some).unwrap_or(0);
        let rows = known.into_iter().zip(entries).enumerate().map(|(at, (row, entry))| match row {
            Some(mut row) => {
                self.on_sheet(|sheet| row.tell(entry, sheet, now));
                row
            }
            None => {
                let waits = moments.next().map_or(0.0, |moment| (moment - now).as_secs_f64());
                let waits = if at < last { waits + ROOM } else { waits };
                Row::new(entry, own.form.get(), waits, at as f64)
            }
        });
        let rows: Vec<Row> = rows.collect();
        own.rows.replace(rows);
        before.iter().for_each(|row| self.let_go(row));
        self.tell(plays);
    }

    /// Brings these in one after another, the first one first: on top of a stack, or below the others in a list.
    pub fn bring(&self, new: Vec<Entry>) {
        if new.is_empty() {
            return;
        }
        let (own, now) = (self.imp(), Instant::now());
        let moments = self.turns().borrow_mut().give(new.len(), now);
        own.coming.borrow_mut().extend(moments.zip(new));
        if motion::may_play(self) {
            self.wake();
        } else if own.calm.is_due(now) {
            self.settle();
        }
    }

    /// Shows at once where everything is going to.
    pub fn settle(&self) {
        let own = self.imp();
        let coming = own.coming.take();
        coming.into_iter().for_each(|(_, entry)| self.take_in(entry));
        self.tell(false);
    }

    /// Without room for another row in a list, it takes that of the oldest one, so that all others stand still.
    fn take_in(&self, entry: Entry) {
        let (own, form) = (self.imp(), self.imp().form.get());
        let room = self.room();
        let mut rows = own.rows.borrow_mut();
        if form == Form::Stack {
            rows.insert(0, Row::new(entry, form, 0.0, -1.0));
            rows.truncate(KEPT);
        } else if rows.len() < room {
            let at = rows.len();
            rows.push(Row::new(entry, form, 0.0, at as f64));
        } else {
            let at = own.next.get() % rows.len();
            own.next.set(at + 1);
            let before = std::mem::replace(&mut rows[at], Row::new(entry, form, AFTER, at as f64));
            self.let_go(&before);
        }
    }

    /// Something has no place any more, and leaves.
    fn let_go(&self, row: &Row) {
        let can_be_seen = row.entrance.light() > 0.0 && row.place.at() < self.room() as f64;
        if !can_be_seen || !motion::may_play(self) {
            return;
        }
        let place = (0.0, row.place.at() * f64::from(px(LINE)));
        let node = self.on_sheet(|sheet| picture(|snapshot| row.show(sheet, snapshot)));
        self.imp().ghosts.borrow_mut().extend(node.map(|node| Ghost::new(node, place)));
    }

    /// Says what is there now, and begins to move or ends that.
    fn tell(&self, plays: bool) {
        let own = self.imp();
        let words: Vec<String> = {
            let rows = own.rows.borrow();
            let shown = rows.iter().take(self.room());
            shown.map(|row| format!("{} {}", row.entry.name, row.entry.about)).collect()
        };
        self.update_property(&[gtk::accessible::Property::Label(&words.join(", "))]);
        if plays {
            self.wake();
        } else {
            own.rows.borrow().iter().enumerate().for_each(|(at, row)| row.settle(at as f64));
            own.ghosts.take();
        }
        self.queue_draw();
    }

    fn wake(&self) {
        if let Some(motor) = self.imp().motor.get() {
            motor.wake();
        }
    }

    fn move_on(&self, seconds: f64) -> bool {
        let (own, now) = (self.imp(), Instant::now());
        let new: Vec<(Instant, Entry)> = {
            let mut coming = own.coming.borrow_mut();
            let count = coming.iter().take_while(|(moment, _)| *moment <= now).count();
            coming.drain(..count).collect()
        };
        let has_new = !new.is_empty();
        new.into_iter().for_each(|(_, entry)| self.take_in(entry));
        if has_new {
            self.tell(true);
        }
        let (mut changes, mut moves) = (has_new, !own.coming.borrow().is_empty());
        for (at, row) in own.rows.borrow().iter().enumerate() {
            let (is_other, goes_on) = row.step(seconds, at, now);
            changes |= is_other;
            moves |= goes_on;
        }
        let mut ghosts = own.ghosts.borrow_mut();
        changes |= !ghosts.is_empty();
        ghosts.retain(|ghost| ghost.exit.step(seconds));
        moves |= !ghosts.is_empty();
        if changes {
            self.queue_draw();
        }
        moves
    }

    /// Finds out how wide everything is. Rows are only written again if that is not what they were written for.
    fn measure_for(&self, rows: &[Row]) {
        let own = self.imp();
        let width = self.width() as f32;
        let mut column = 0.0;
        if own.form.get() == Form::Table {
            let pen = own.pen.get_or_init(|| Pen::new(self));
            let expected = own.expected.borrow();
            let names = rows.iter().map(|row| row.entry.name.as_str()).chain(expected.iter().copied());
            column = names.map(|name| pen.measure(Size::Name, name).0).fold(0.0, f32::max).min(width * 0.45);
        }
        if own.written_for.replace((width, column)) != (width, column) {
            rows.iter().for_each(Row::forget);
        }
    }

    fn on_sheet<T>(&self, run: impl FnOnce(&Sheet) -> T) -> T {
        let own = self.imp();
        let pen = own.pen.get_or_init(|| Pen::new(self));
        let (width, column) = own.written_for.get();
        run(&Sheet { form: own.form.get(), pen, width, column })
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let own = self.imp();
        let (line, room, is_stack) = (f64::from(px(LINE)), self.room(), own.form.get() == Form::Stack);
        let rows = own.rows.borrow();
        self.measure_for(&rows);
        let is_full = !is_stack && rows.len() > room;
        let shown = if is_full { room - 1 } else { room };
        self.on_sheet(|sheet| {
            if is_stack {
                // What comes in stands behind the upper edge.
                let area = graphene::Rect::new(0.0, 0.0, self.width() as f32, self.height() as f32);
                snapshot.push_clip(&area);
            }
            own.ghosts.borrow().iter().for_each(|ghost| ghost.show(self, snapshot));
            for row in rows.iter() {
                let place = row.place.at();
                let below = if is_stack { 0.0 } else { row.entrance.away() * DOWN * f64::from(pxf(1.0)) };
                // Whoever leaves at the lower end gets fainter on the way.
                let light = row.entrance.light() * (shown as f64 - place).clamp(0.0, 1.0);
                moved(self, snapshot, (0.0, place * line + below), light, |snapshot| {
                    row.show(sheet, snapshot)
                });
            }
            if is_full {
                let (top, text) = (line * shown as f64, format!("and {} more", rows.len() - shown));
                let color = look().palette.on_surface_variant.rgba(BESIDE);
                moved(self, snapshot, (0.0, top), 1.0, |snapshot| {
                    let tall = sheet.pen.measure(Size::Name, "0").1;
                    let y = ((line as f32 - tall) / 2.0).round();
                    sheet.pen.write(snapshot, Size::Small, &text, (0.0, y), sheet.width, color);
                });
            }
            if is_stack {
                snapshot.pop();
            }
        });
    }
}

/// Takes the row of every entry that is there already.
fn pair(before: &mut Vec<Row>, entries: &[Entry], form: Form) -> Vec<Option<Row>> {
    let find = |before: &[Row], entry: &Entry| {
        if form == Form::List {
            // Nothing in it ever says something else, and many things have the same name.
            return before.iter().position(|row| row.entry == *entry);
        }
        let is_exact =
            |row: &Row, entry: &Entry| (&row.entry.name, &row.entry.detail) == (&entry.name, &entry.detail);
        let stays = |row: &Row| entries.iter().any(|other| is_exact(row, other));
        let at = before.iter().position(|row| is_exact(row, entry));
        at.or_else(|| before.iter().position(|row| row.entry.name == entry.name && !stays(row)))
    };
    entries.iter().map(|entry| find(before, entry).map(|at| before.remove(at))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(before: &[(&str, &str, &str)], after: &[(&str, &str, &str)], form: Form) -> Vec<Option<f64>> {
        let entry = |(name, detail, about): &(&str, &str, &str)| Entry::new(*name, *detail, *about);
        let row = |(at, text)| Row::new(entry(text), form, 0.0, at as f64);
        let mut before: Vec<Row> = before.iter().enumerate().map(row).collect();
        let after: Vec<Entry> = after.iter().map(entry).collect();
        pair(&mut before, &after, form).iter().map(|row| row.as_ref().map(|row| row.place.at())).collect()
    }

    #[test]
    fn things_with_the_same_name_keep_their_rows() {
        let before = [("source", "", "3 MB"), ("linux", "7.2", "2 MB"), ("source", "", "1 MB")];
        let after = [("source", "", "9 MB"), ("source", "", "3 MB"), ("linux", "7.2", "2 MB")];
        assert_eq!(found(&before, &after, Form::List), [None, Some(0.0), Some(1.0)]);
    }

    #[test]
    fn a_line_that_says_something_new_is_the_same_line() {
        let before = [("nixpkgs", "1a", "Copying"), ("nixpkgs", "2b", "Here"), ("mango", "", "Asking")];
        let after = [("nixpkgs", "1a → 3c", "Here"), ("nixpkgs", "2b", "Here"), ("mango", "4d", "Copying")];
        assert_eq!(found(&before, &after, Form::Table), [Some(0.0), Some(1.0), Some(2.0)]);
    }
}
