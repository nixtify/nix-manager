//! Names with a few words about each of them, in as many rows as there is room for. A row that gets another name lets its
//! letters look for their place, and in a stack new ones push the others down.

use std::{
    cell::{Cell, OnceCell, RefCell},
    time::{Duration, Instant},
};

use gtk::{Orientation, glib, graphene, prelude::*, subclass::prelude::*};

use super::{
    super::{
        logo::decoded,
        look, motion,
        motion::Spring,
        style::CAPTION,
        widgets::{px, pxf},
    },
    pen::{self, APART, Pen, Size},
};

/// Height of a row.
const LINE: f32 = 26.0;
/// So many rows a stack remembers, for the case that it gets taller.
const KEPT: usize = 60;
/// How often letters that look for their place are other ones.
const TURN: Duration = Duration::from_millis(60);
/// How long a name needs until all of its letters are found, in seconds.
pub const DECODES: f64 = 0.45;
/// How much light is on what is said about a name.
const BESIDE: f32 = 0.8;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub name: String,
    /// Stands behind the name.
    pub detail: String,
    /// This much at the end of the detail is not known yet, in letters.
    pub open: usize,
    /// Stands at the right edge.
    pub about: String,
}

impl Entry {
    pub fn new(name: impl Into<String>, detail: impl Into<String>, about: impl Into<String>) -> Self {
        Self { name: name.into(), detail: detail.into(), open: 0, about: about.into() }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Form {
    #[default]
    List,
    /// What everybody knows, so no letter has to look for its place.
    Plain,
    /// All details begin at the same place.
    Table,
    /// What is done, the newest at the top.
    Stack,
}

impl Form {
    /// Whether its letters look for their place. What comes into a stack has been seen before.
    fn opens(self) -> bool {
        matches!(self, Self::List | Self::Table)
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Names {
        pub(super) form: Cell<Form>,
        /// It wants exactly so many rows. Otherwise it takes the room there is.
        pub(super) rows: Cell<Option<usize>>,
        /// With the moment when each came into its row.
        pub(super) entries: RefCell<Vec<(Entry, Instant)>>,
        /// The row that `add` takes next, once all of them are taken.
        pub(super) next: Cell<usize>,
        /// How far a stack still is from its place, in rows.
        pub(super) away: Spring,
        pub(super) moves: Cell<bool>,
        /// Whether letters look for their place right now.
        pub(super) stirs: Cell<bool>,
        pub(super) pen: OnceCell<Pen>,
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

    impl ObjectImpl for Names {}

    impl WidgetImpl for Names {
        fn measure(&self, orientation: Orientation, _: i32) -> (i32, i32, i32, i32) {
            let rows = |count: usize| px(LINE) * count as i32;
            match (orientation, self.rows.get()) {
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
    fn with(form: Form) -> Self {
        let names: Self = glib::Object::builder().property("hexpand", true).property("vexpand", true).build();
        names.add_css_class("content");
        names.imp().form.set(form);
        names
    }

    pub fn list() -> Self {
        Self::with(Form::List)
    }

    pub fn plain() -> Self {
        Self::with(Form::Plain)
    }

    pub fn table() -> Self {
        Self::with(Form::Table)
    }

    pub fn stack() -> Self {
        Self::with(Form::Stack)
    }

    /// Asks for exactly so many rows from now on. Before that, it takes the room there is.
    pub fn set_rows(&self, rows: usize) {
        if self.imp().rows.replace(Some(rows)) != Some(rows) {
            self.set_vexpand(false);
            self.queue_resize();
        }
    }

    /// How many rows there is room for.
    pub fn room(&self) -> usize {
        (self.height() / px(LINE)).max(1) as usize
    }

    pub fn has_any(&self) -> bool {
        !self.imp().entries.borrow().is_empty()
    }

    /// Shows these from the top. If there are too many of them, the last row says how many are left.
    pub fn show(&self, entries: Vec<Entry>) {
        let own = self.imp();
        let now = Instant::now();
        let is_same = {
            let before = own.entries.borrow();
            before.len() == entries.len() && before.iter().zip(&entries).all(|((old, _), new)| old == new)
        };
        if is_same {
            return;
        }
        let before = own.entries.take();
        let since = |entry: Entry| {
            let known = before.iter().find(|(old, _)| old.name == entry.name);
            let since = known.map_or(now, |(_, since)| *since);
            (entry, since)
        };
        own.entries.replace(entries.into_iter().map(since).collect());
        self.tell();
    }

    /// Adds one below the others. Without room for it, it takes the row of the oldest one, so that nothing moves.
    pub fn add(&self, entry: Entry) {
        let own = self.imp();
        {
            let (mut entries, room) = (own.entries.borrow_mut(), self.room());
            let entry = (entry, Instant::now());
            if entries.len() < room {
                entries.push(entry);
            } else {
                let row = own.next.get() % entries.len();
                entries[row] = entry;
                own.next.set(row + 1);
            }
        }
        self.tell();
    }

    /// Puts these on top of a stack. The others move down.
    pub fn push(&self, new: Vec<Entry>) {
        if new.is_empty() {
            return;
        }
        let own = self.imp();
        let count = new.len();
        {
            let (mut entries, now) = (own.entries.borrow_mut(), Instant::now());
            entries.splice(0..0, new.into_iter().map(|entry| (entry, now)));
            entries.truncate(KEPT);
        }
        self.tell();
        if !look().animations || !self.is_mapped() {
            return;
        }
        own.away.jump(own.away.at() - count as f64);
        if !own.moves.replace(true) {
            motion::run(self, |names, seconds| {
                let moves = names.imp().away.step(0.0, seconds, 170.0, 0.0);
                names.imp().moves.set(moves);
                names.queue_draw();
                moves
            });
        }
    }

    fn tell(&self) {
        let entries = self.imp().entries.borrow();
        let words: Vec<String> = entries
            .iter()
            .take(self.room())
            .map(|(entry, _)| format!("{} {}", entry.name, entry.about))
            .collect();
        self.update_property(&[gtk::accessible::Property::Label(&words.join(", "))]);
        self.queue_draw();
        self.stir();
    }

    /// Draws again as long as letters look for their place, and once more when all of them are there.
    fn stir(&self) {
        let own = self.imp();
        if !own.form.get().opens() || !look().animations || own.stirs.replace(true) {
            return;
        }
        let names = self.downgrade();
        glib::timeout_add_local(TURN, move || {
            let Some(names) = names.upgrade() else { return glib::ControlFlow::Break };
            names.queue_draw();
            let is_seen = names.is_mapped();
            let is_open =
                |(entry, since): &(Entry, Instant)| known(*since) < 1.0 || is_seen && entry.open > 0;
            let goes_on = names.imp().entries.borrow().iter().any(is_open);
            names.imp().stirs.set(goes_on);
            if goes_on { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let own = self.imp();
        if own.form.get() == Form::Stack {
            return self.draw_stack(snapshot);
        }
        let (look, entries) = (look(), own.entries.borrow());
        let palette = &look.palette;
        let pen = own.pen.get_or_init(|| Pen::new(self));
        let (width, line, apart) = (self.width() as f32, px(LINE) as f32, px(APART) as f32);
        let tall = pen.measure(Size::Name, "0").1;
        let place = |row: usize| (line * row as f32 + (line - tall) / 2.0).round();
        let quiet = palette.on_surface_variant;

        let room = self.room();
        let shown = if entries.len() > room { room - 1 } else { entries.len() };
        let widest = |text: fn(&Entry) -> &str, size: Size| {
            entries[..shown].iter().map(|(entry, _)| pen.measure(size, text(entry)).0).fold(0.0, f32::max)
        };
        let (is_table, opens) = (own.form.get() == Form::Table, own.form.get().opens() && look.animations);
        let column = if is_table { widest(|entry| &entry.name, Size::Name).min(width * 0.45) } else { 0.0 };
        for (row, (entry, since)) in entries[..shown].iter().enumerate() {
            let (y, known) = (place(row), if opens { known(*since) } else { 1.0 });
            let spell = |text: &str| if known < 1.0 { decoded(text, known) } else { text.to_string() };
            let mut end = width;
            if !entry.about.is_empty() {
                let (wide, _) = pen.measure(Size::Small, &entry.about);
                end -= wide;
                pen.write(snapshot, Size::Small, &entry.about, (end, y), wide + 1.0, quiet.rgba(1.0));
                end -= apart;
            }
            let room = if is_table { column + 1.0 } else { end };
            let taken = pen.write(
                snapshot,
                Size::Name,
                &spell(&entry.name),
                (0.0, y),
                room,
                palette.on_surface.rgba(1.0),
            );
            let start = if is_table { column } else { taken } + 2.0 * apart;
            if !entry.detail.is_empty() && end - start > line {
                let detail = match entry.open {
                    open @ 1.. if look.animations => unfinished(&entry.detail, open),
                    _ => spell(&entry.detail),
                };
                pen.write(snapshot, Size::Small, &detail, (start, y), end - start, quiet.rgba(BESIDE));
            }
        }
        if shown < entries.len() {
            let text = format!("and {} more", entries.len() - shown);
            pen.write(snapshot, Size::Small, &text, (0.0, place(shown)), width, quiet.rgba(BESIDE));
        }
    }
}

impl Names {
    fn draw_stack(&self, snapshot: &gtk::Snapshot) {
        let own = self.imp();
        let palette = &look().palette;
        let pen = own.pen.get_or_init(|| Pen::new(self));
        let (width, line, apart) = (self.width() as f32, px(LINE) as f32, px(APART) as f32);
        let tall = pen.measure(Size::Name, "0").1;
        let (sign, quiet) = (pxf(CAPTION).round(), palette.on_surface_variant);
        let away = motion::whole(self, own.away.at() * f64::from(line)) as f32;
        snapshot.push_clip(&graphene::Rect::new(0.0, 0.0, width, self.height() as f32));
        for (row, (entry, _)) in own.entries.borrow().iter().enumerate() {
            let top = line * row as f32 + away;
            if top + line <= 0.0 || top + line > self.height() as f32 && away == 0.0 {
                continue;
            }
            let y = top + ((line - tall) / 2.0).round();
            let mut end = width - sign;
            pen::check(snapshot, (end, y + ((tall - sign) / 2.0).round()), sign, &quiet.rgba(BESIDE));
            let (wide, _) = pen.measure(Size::Small, &entry.about);
            end -= wide + apart;
            pen.write(snapshot, Size::Small, &entry.about, (end, y), wide + 1.0, quiet.rgba(BESIDE));
            let room = end - apart;
            let taken = pen.write(snapshot, Size::Name, &entry.name, (0.0, y), room, quiet.rgba(1.0)) + apart;
            if room - taken > line {
                pen.write(snapshot, Size::Small, &entry.detail, (taken, y), room - taken, quiet.rgba(BESIDE));
            }
        }
        snapshot.pop();
    }
}

/// How much of a name is known.
fn known(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() / DECODES
}

/// The last letters are still looking for their place.
fn unfinished(text: &str, open: usize) -> String {
    let known = text.chars().count().saturating_sub(open);
    let at = text.char_indices().nth(known).map_or(text.len(), |(at, _)| at);
    format!("{}{}", &text[..at], decoded(&text[at..], 0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_end_is_open() {
        let text = unfinished("3b2b28e → 693ebc6", 7);
        assert!(text.starts_with("3b2b28e → "));
        assert_eq!(text.chars().count(), 17);
        assert_eq!(unfinished("ab", 5).len(), 2);
        assert_eq!(unfinished("ab", 0), "ab");
    }
}
