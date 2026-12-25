//! Names with a few words about each of them, in as many rows as there is room for. A row that gets another name lets its
//! letters look for their place. Nothing in here ever changes its size.

use std::{
    cell::{Cell, OnceCell, RefCell},
    time::Instant,
};

use gtk::{Orientation, glib, prelude::*, subclass::prelude::*};

use super::{
    logo::decoded,
    look,
    pen::{APART, Pen, Size},
    widgets::px,
};

/// Height of a row.
const LINE: f32 = 26.0;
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

#[derive(Clone, Copy, Default)]
struct Shape {
    /// It wants exactly so many rows. Otherwise it takes the room there is.
    rows: Option<usize>,
    /// Whether all details begin at the same place.
    is_table: bool,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Names {
        pub(super) shape: Cell<Shape>,
        /// With the moment when each came into its row.
        pub(super) entries: RefCell<Vec<(Entry, Instant)>>,
        /// The row that `add` takes next, once all of them are taken.
        pub(super) next: Cell<usize>,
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
            match (orientation, self.shape.get().rows) {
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
    fn with(shape: Shape) -> Self {
        let names: Self = glib::Object::builder().property("hexpand", true).build();
        names.set_vexpand(shape.rows.is_none());
        names.add_css_class("content");
        names.imp().shape.set(shape);
        names
    }

    /// Takes the room there is.
    pub fn new() -> Self {
        Self::with(Shape::default())
    }

    /// Takes the room there is, and its details stand below each other.
    pub fn table() -> Self {
        Self::with(Shape { is_table: true, ..Shape::default() })
    }

    pub fn few(rows: usize) -> Self {
        Self::with(Shape { rows: Some(rows), ..Shape::default() })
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

    fn tell(&self) {
        let entries = self.imp().entries.borrow();
        let words: Vec<String> = entries
            .iter()
            .take(self.room())
            .map(|(entry, _)| format!("{} {}", entry.name, entry.about))
            .collect();
        self.update_property(&[gtk::accessible::Property::Label(&words.join(", "))]);
        self.queue_draw();
    }

    /// Draws again as long as letters look for their place.
    pub fn beat(&self) {
        let entries = self.imp().entries.borrow();
        let is_open = |(entry, since): &(Entry, Instant)| entry.open > 0 || known(*since) < 1.0;
        if look().animations && entries.iter().take(self.room()).any(is_open) {
            self.queue_draw();
        }
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let own = self.imp();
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
        let is_table = own.shape.get().is_table;
        let column = if is_table { widest(|entry| &entry.name, Size::Name).min(width * 0.45) } else { 0.0 };
        for (row, (entry, since)) in entries[..shown].iter().enumerate() {
            let (y, known) = (place(row), if look.animations { known(*since) } else { 1.0 });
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
