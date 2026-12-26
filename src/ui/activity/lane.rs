//! The row of one package that is loaded or built: what it is, how far it is, and a bar or the last thing it said.

use std::{
    cell::{Cell, OnceCell, Ref, RefCell},
    time::Instant,
};

use gtk::{Orientation, gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};

use super::{
    super::{
        logo::decoded,
        look,
        motion::Spring,
        style::CAPTION,
        widgets::{px, pxf},
        words,
    },
    arrival::Entrance,
    flow::{Calm, Flow},
    pen::{self, APART, Kept, Melt, Pen, Size, picture},
    phrase::{Form, QUICK},
    row::{DECODES, TURN},
};
use crate::engine::{
    live::{Item, ItemKind, ItemState, State},
    nixlog::duration,
};

/// Height of a row, and the width that it wants.
pub const TALL: f32 = 40.0;
pub const WIDE: f32 = 300.0;
const BAR: f32 = 4.0;
/// How much light a package has that is done, and its bar.
const PAST: (f32, f32) = (0.42, 0.3);

/// What a row says about its package.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Words {
    name: String,
    version: String,
    /// Where it stands, and what only somebody wants to know who looks closer.
    detail: String,
    more: String,
    /// How large a download is that is on its way. Both of them follow from that and from the bar.
    size: u64,
    /// The last thing that a build said. A download has a bar instead.
    said: Option<String>,
    is_over: bool,
    has_failed: bool,
}

impl Words {
    pub fn of(item: &Item, is_over: bool, state: &State) -> Self {
        let has_failed = item.state == ItemState::Failed;
        let mut words = Self {
            name: item.full_name(),
            version: words::version(&item.version),
            is_over,
            has_failed,
            ..Self::default()
        };
        let end = match () {
            () if has_failed => Some("Failed"),
            () if is_over => Some("Done"),
            () => None,
        };
        if item.kind == ItemKind::Build {
            words.said = Some(item.said.clone());
            let phase = if item.phase.is_empty() { "Building" } else { item.phase };
            let spent = item.took.or_else(|| item.since.map(|since| since.elapsed())).unwrap_or_default();
            (words.detail, words.more) = match end {
                Some(end) => (end.into(), duration(spent)),
                None => {
                    let usual = state.past.build(item).filter(|usual| usual.as_secs() > 0);
                    let usual = usual.map(|usual| format!("Usually {}", duration(usual)));
                    (format!("{phase}  {}", duration(spent)), usual.unwrap_or_default())
                }
            };
        } else {
            match (end, item.weight()) {
                (Some(end), 0) => words.detail = end.into(),
                (Some(end), size) => (words.detail, words.more) = (end.into(), words::size(size)),
                (None, 0) => words.detail = "Starting".into(),
                (None, size) => words.size = size,
            }
        }
        words
    }

    /// The detail and more about it, if this part of a download is here.
    fn figures(&self, part: f64) -> (String, String) {
        if self.size == 0 {
            return (self.detail.clone(), self.more.clone());
        }
        // The place for the percent is always as wide.
        let percent = format!("{:>5}", Form::Percent.write(part * 100.0));
        (percent, Form::SizeOf(self.size, " of ").write(part * self.size as f64))
    }

    /// Whether both say the same, all but numbers that go on.
    fn is_like(&self, other: &Self) -> bool {
        (self.is_over, self.has_failed, &self.said) == (other.is_over, other.has_failed, &other.said)
            && (self.size == 0) == (other.size == 0)
    }
}

mod imp {
    use super::*;

    pub struct Lane {
        pub(super) words: RefCell<Words>,
        /// The package that is shown, by the moment when it came in.
        pub(super) since: Cell<Option<Instant>>,
        /// How much of a download is here, for the bar and for what stands above it.
        pub(super) part: Flow,
        /// The detail and more, as they are written now, and since when.
        pub(super) figures: RefCell<(String, String)>,
        pub(super) written: Cell<Option<Instant>>,
        /// How wide the bar was when it was drawn.
        pub(super) bar: Cell<f32>,
        /// How much of the letters is known, and how long they have been the same.
        pub(super) known: Cell<f64>,
        pub(super) stood: Cell<f64>,
        pub(super) calm: Calm,
        pub(super) melt: Melt,
        /// Everything but the bar.
        pub(super) kept: Kept,
        /// Whether it says everything.
        pub(super) is_open: Cell<bool>,
        pub(super) pen: OnceCell<Pen>,
        /// How it comes in, and how it glides to another place, in rows.
        pub(super) entrance: RefCell<Entrance>,
        pub(super) place: Spring,
    }

    impl Default for Lane {
        fn default() -> Self {
            Self {
                words: RefCell::default(),
                since: Cell::default(),
                part: Flow::new(0.002),
                figures: RefCell::default(),
                written: Cell::default(),
                bar: Cell::default(),
                known: Cell::default(),
                stood: Cell::default(),
                calm: Calm::default(),
                melt: Melt::default(),
                kept: Kept::default(),
                is_open: Cell::default(),
                pen: OnceCell::default(),
                entrance: RefCell::default(),
                place: Spring::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Lane {
        const NAME: &'static str = "NixManagerLane";
        type Type = super::Lane;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("lane");
            class.set_accessible_role(gtk::AccessibleRole::ListItem);
        }
    }

    impl ObjectImpl for Lane {}

    impl WidgetImpl for Lane {
        fn measure(&self, orientation: Orientation, _: i32) -> (i32, i32, i32, i32) {
            (0, px(if orientation == Orientation::Horizontal { WIDE } else { TALL }), -1, -1)
        }

        fn size_allocate(&self, _: i32, _: i32, _: i32) {
            self.kept.forget();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.melt.show(snapshot, |snapshot| self.obj().draw(snapshot));
        }
    }
}

glib::wrapper! {
    pub struct Lane(ObjectSubclass<imp::Lane>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for Lane {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl Lane {
    pub fn set_open(&self, is_open: bool) {
        if self.imp().is_open.replace(is_open) != is_open {
            self.renew();
        }
    }

    fn renew(&self) {
        self.imp().kept.forget();
        self.queue_draw();
    }

    /// Whether it shows the package that came in then.
    pub fn is_for(&self, since: Option<Instant>) -> bool {
        self.imp().since.get() == since
    }

    pub fn is_empty(&self) -> bool {
        self.imp().since.get().is_none()
    }

    /// Everything in it as it is now, for the moment after it is gone.
    pub fn picture(&self) -> Option<gsk::RenderNode> {
        picture(|snapshot| self.draw(snapshot))
    }

    pub fn clear(&self) {
        let own = self.imp();
        own.since.set(None);
        own.words.take();
        own.melt.end();
        self.renew();
    }

    /// Another package comes into this row, after so many seconds.
    pub fn take(&self, words: Words, part: f64, since: Instant, waits: f64) {
        let own = self.imp();
        own.since.set(Some(since));
        self.enter(waits);
        own.melt.end();
        own.part.jump(part);
        own.figures.replace(words.figures(part));
        own.words.replace(words);
        // What it says now can be read for a while.
        own.calm.is_due(since);
        self.name();
        self.renew();
    }

    /// Lets it fly in, after so many seconds.
    pub fn enter(&self, waits: f64) {
        self.imp().entrance.replace(Entrance::after(waits));
        self.imp().known.set(0.0);
    }

    fn name(&self) {
        let words = self.imp().words.borrow();
        let about = if words.is_over { words.detail.as_str() } else { "in progress" };
        let text = format!("{} {}, {about}", words.name, words.version);
        self.update_property(&[gtk::accessible::Property::Label(&text)]);
    }

    /// Says what is new about its package. What a build says changes all the time, and has to wait until the last thing
    /// could be read.
    pub fn tell(&self, mut words: Words, part: f64, now: Instant, plays: bool) {
        let own = self.imp();
        if plays {
            own.part.aim(part);
        }
        let (is_like, ends) = {
            let before = own.words.borrow();
            let ends = words.is_over != before.is_over || words.has_failed != before.has_failed;
            if words == *before && (plays || part == own.part.at()) {
                return;
            }
            (words.is_like(&before), ends)
        };
        let may_say = ends || (!is_like || !plays) && own.calm.is_due(now);
        if !plays {
            if may_say {
                own.words.replace(words);
                own.part.jump(part);
                self.settle();
            }
            return;
        }
        if !is_like && !may_say {
            words.said.clone_from(&own.words.borrow().said);
        } else if !is_like {
            own.melt.begin(self.picture());
        }
        own.words.replace(words);
        if ends {
            self.name();
        }
        if !is_like && may_say {
            self.write(now);
            self.renew();
        }
    }

    /// Ends everything that is on its way.
    pub fn settle(&self) {
        let own = self.imp();
        own.entrance.borrow().end();
        own.known.set(1.0);
        own.part.arrive();
        own.melt.end();
        self.write(Instant::now());
        self.renew();
    }

    fn write(&self, now: Instant) -> bool {
        let own = self.imp();
        let figures = own.words.borrow().figures(own.part.at());
        let is_other = *own.figures.borrow() != figures;
        if is_other {
            own.figures.replace(figures);
            own.written.set(Some(now));
            own.kept.forget();
        }
        is_other
    }

    fn bar(&self) -> f32 {
        (self.imp().part.at() as f32 * self.width() as f32).round()
    }

    /// Moves what is in it on by some seconds, and says whether it still moves.
    pub fn step(&self, seconds: f64, now: Instant) -> bool {
        let own = self.imp();
        if self.is_empty() || own.entrance.borrow().light() == 0.0 {
            return false;
        }
        let (runs, melts) = (own.part.step(seconds), own.melt.step(seconds));
        let known = own.known.get();
        if known < 1.0 {
            own.known.set((known + seconds / DECODES).min(1.0));
            own.stood.set(own.stood.get() + seconds);
        }
        let is_new = known < 1.0 && (own.stood.get() >= TURN || own.known.get() == 1.0);
        if is_new {
            own.stood.set(0.0);
            own.kept.forget();
        }
        let is_due = own.written.get().is_none_or(|written| now - written >= QUICK);
        let is_other = is_due && self.write(now);
        if melts || is_new || is_other || self.bar() != own.bar.get() {
            self.queue_draw();
        }
        runs || melts || own.known.get() < 1.0 || !is_due
    }

    pub fn entrance(&self) -> Ref<'_, Entrance> {
        self.imp().entrance.borrow()
    }

    pub fn place(&self) -> &Spring {
        &self.imp().place
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let own = self.imp();
        let words = own.words.borrow();
        if words.name.is_empty() {
            return;
        }
        let pen = own.pen.get_or_init(|| Pen::new(self));
        own.kept.show(snapshot, |snapshot| self.write_words(&words, pen, snapshot));
        own.bar.set(self.bar());
        if words.said.is_some() {
            return;
        }
        // Both kinds of rows end at the same height, so that the space between them is the same.
        let (look, room, bar) = (look(), self.width() as f32, pxf(BAR).round());
        let palette = &look.palette;
        let top = self.second_line(pen, &words) + (pen.base(Size::Name) - bar).round();
        let radius = bar / 2.0 * look.corners.min(1.0);
        let fill = |wide: f32, color: gdk::RGBA| {
            let area = graphene::Rect::new(0.0, top, wide, bar);
            snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(area, radius));
            snapshot.append_color(&color, &area);
            snapshot.pop();
        };
        fill(room, palette.surface_highest.rgba(1.0));
        if own.bar.get() > 0.0 {
            let filled = if words.is_over && !words.has_failed { PAST.1 } else { 1.0 };
            fill(own.bar.get().max(bar), palette.surface_highest.mix(palette.primary, filled).rgba(1.0));
        }
    }

    fn second_line(&self, pen: &Pen, words: &Words) -> f32 {
        (pen.measure(Size::Name, &words.name).1 + pxf(2.0)).round()
    }

    fn write_words(&self, words: &Words, pen: &Pen, snapshot: &gtk::Snapshot) {
        let own = self.imp();
        let palette = &look().palette;
        let light = if words.is_over && !words.has_failed { PAST.0 } else { 1.0 };
        let write = |size: Size, text: &str, place: (f32, f32), room: f32, color: gdk::RGBA| {
            pen.write(snapshot, size, text, place, room, color)
        };
        let apart = pxf(APART).round();
        let (_, tall) = pen.measure(Size::Name, &words.name);
        let quiet = palette.on_surface_variant.rgba(light);
        let (detail, more) = &*own.figures.borrow();

        let (wide, _) = pen.measure(Size::Small, detail);
        let mut end = self.width() as f32 - wide;
        let color = if words.has_failed { palette.error.rgba(1.0) } else { quiet };
        write(Size::Small, detail, (end, 0.0), wide + 1.0, color);
        if words.is_over && !words.has_failed {
            let side = pxf(CAPTION).round();
            end -= side + apart / 2.0;
            pen::check(snapshot, (end, ((tall - side) / 2.0).round()), side, &quiet);
        }
        if own.is_open.get() && !more.is_empty() {
            let (wide, _) = pen.measure(Size::Small, more);
            end -= wide + 1.5 * apart;
            write(Size::Small, more, (end, 0.0), wide + 1.0, quiet);
        }

        let known = own.known.get();
        let spell = |text: &str| if known < 1.0 { decoded(text, known) } else { text.to_string() };
        let room = end - apart;
        let taken =
            write(Size::Name, &spell(&words.name), (0.0, 0.0), room, palette.on_surface.rgba(light)) + apart;
        if !words.version.is_empty() && room - taken > pxf(24.0) {
            write(Size::Small, &spell(&words.version), (taken, 0.0), room - taken, quiet);
        }
        if let Some(said) = &words.said {
            let (place, color) =
                ((0.0, self.second_line(pen, words)), palette.on_surface_variant.rgba(light * 0.8));
            write(Size::Small, said, place, self.width() as f32, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_say_less_than_they_know() {
        let state = State::default();
        let mut item = Item { name: "mpv".into(), state: ItemState::Active, size: 900, ..Item::default() };
        (item.arrived, item.to_arrive) = (1_100_000, 2_000_000);
        let words = |item: &Item, is_over| Words::of(item, is_over, &state).figures(item.fraction());
        assert_eq!(words(&item, false), (" 55 %".into(), "1.1 of 2.0 MB".into()));
        assert_eq!(words(&item, true), ("Done".into(), "2.0 MB".into()));
        (item.kind, item.phase) = (ItemKind::Build, "Compiling");
        assert_eq!(words(&item, false), ("Compiling  0 s".into(), String::new()));
        (item.version, item.state) = ("0.42".into(), ItemState::Failed);
        assert_eq!(words(&item, true).0, "Failed");
    }

    #[test]
    fn a_row_only_melts_for_what_has_to_be_read() {
        let state = State::default();
        let mut item = Item { name: "mpv".into(), state: ItemState::Active, size: 900, ..Item::default() };
        let words = |item: &Item, is_over| Words::of(item, is_over, &state);
        let before = words(&item, false);
        item.arrived = 300;
        assert!(words(&item, false).is_like(&before) && !words(&item, true).is_like(&before));
        item.kind = ItemKind::Build;
        let before = words(&item, false);
        item.phase = "Compiling";
        assert!(words(&item, false).is_like(&before));
        item.said = "Linking".into();
        assert!(!words(&item, false).is_like(&before));
    }
}
