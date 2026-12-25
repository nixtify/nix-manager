//! What is being loaded and built right now. Every package has a row with two lines, all of them equally tall, in as many
//! rows and columns as there is room for. Nothing in here changes its size, so a job with a thousand packages never makes
//! the window measure itself again.

use std::{
    cell::{Cell, OnceCell, RefCell},
    time::Instant,
};

use gtk::{Orientation, glib, graphene, gsk, pango, prelude::*, subclass::prelude::*};

use super::{
    logo::decoded,
    look,
    seats::{Seat, Seats},
    style::{BODY, CAPTION},
    widgets::{icon_path, px, pxf},
    words,
};
use crate::engine::{
    live::{Item, ItemKind, ItemState, State},
    nixlog::duration,
};

/// Height of a row with the space below it. What is left over goes between the rows, up to the second height.
const PITCH: (f32, f32) = (52.0, 60.0);
/// Space below a row, and between two columns.
const SPACE: (f32, f32) = (12.0, 28.0);
/// A column needs this much width before there is a second one.
const COLUMN: f32 = 300.0;
/// Room for the words about packages without a row.
const REST: f32 = 20.0;
/// Between the parts of a line.
const APART: f32 = 10.0;
const BAR: f32 = 4.0;
/// How long a name needs until all of its letters are found, in seconds.
const DECODES: f64 = 0.45;
/// How much light a package has that is done, and its bar.
const PAST: (f32, f32) = (0.42, 0.3);

/// What a row says about its package. Everything in it is ready to be drawn.
#[derive(Clone, Debug, Default, PartialEq)]
struct Words {
    name: String,
    version: String,
    /// What it is about, and the same with everything there is to know.
    detail: String,
    more: String,
    /// The last thing that a build said. A download has a bar instead.
    said: Option<String>,
    is_over: bool,
    has_failed: bool,
}

impl Words {
    fn of(item: &Item, is_over: bool, state: &State) -> Self {
        let mut words =
            Self { name: item.name.clone(), version: item.version.clone(), is_over, ..Self::default() };
        words.has_failed = item.state == ItemState::Failed;
        let time = |time| duration(time);
        let detail = |text: &str| (text.to_string(), text.to_string());
        if item.kind == ItemKind::Build {
            words.said = Some(item.said.clone());
            let phase = if item.phase.is_empty() { "Building" } else { item.phase };
            let spent = item.took.or_else(|| item.since.map(|since| since.elapsed())).unwrap_or_default();
            (words.detail, words.more) = match () {
                () if words.has_failed => detail("Failed"),
                () if is_over => ("Done".into(), format!("Built in {}", time(spent))),
                () => {
                    let known = state.past.build(item).filter(|known| known.as_secs() > 0);
                    let now = format!("{phase}  {}", time(spent));
                    let last = known.map(|known| format!("{phase}  {} of about {}", time(spent), time(known)));
                    (now.clone(), last.unwrap_or(now))
                }
            };
            return words;
        }
        let part = format!("{} %", (item.fraction() * 100.0).floor());
        (words.detail, words.more) = match (is_over, item.weight()) {
            (true, 0) => detail("Done"),
            (true, size) => ("Done".into(), format!("{}  Done", words::size(size))),
            (false, 0) => detail("Starting"),
            (false, size) => {
                let arrived = if item.to_arrive > 0 { item.arrived } else { item.done };
                (part.clone(), format!("{}  {part:>5}", words::share(arrived, size)))
            }
        };
        words
    }
}

mod imp {
    use super::*;

    pub(super) struct Layouts {
        pub(super) name: pango::Layout,
        /// Everything that is not the name.
        pub(super) small: pango::Layout,
    }

    /// One package.
    #[derive(Default)]
    pub struct Lane {
        pub(super) words: RefCell<Words>,
        /// How much of a download is here.
        pub(super) part: Cell<f64>,
        pub(super) since: Cell<Option<Instant>>,
        /// Whether it says everything.
        pub(super) is_open: Cell<bool>,
        pub(super) layouts: OnceCell<Layouts>,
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
            let wanted = if orientation == Orientation::Horizontal { COLUMN } else { PITCH.0 - SPACE.0 };
            (0, px(wanted), -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().draw(snapshot);
        }
    }

    #[derive(Default)]
    pub struct Lanes {
        pub(super) lanes: RefCell<Vec<super::Lane>>,
        pub(super) seats: RefCell<Seats>,
        /// How many of them there is room for.
        pub(super) room: Cell<usize>,
        pub(super) rest: OnceCell<gtk::Inscription>,
        pub(super) is_detailed: Cell<bool>,
        /// The row that the mouse or the keyboard is at.
        pub(super) pointed: Cell<Option<usize>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Lanes {
        const NAME: &'static str = "NixManagerLanes";
        type Type = super::Lanes;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("lanes");
            class.set_accessible_role(gtk::AccessibleRole::List);
        }
    }

    impl ObjectImpl for Lanes {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().set_up();
        }

        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Lanes {
        fn measure(&self, orientation: Orientation, _: i32) -> (i32, i32, i32, i32) {
            // It takes the room there is, whatever goes on.
            if orientation == Orientation::Horizontal {
                (0, px(COLUMN), -1, -1)
            } else {
                (px(PITCH.0), px(PITCH.0 * 4.0), -1, -1)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            self.obj().arrange(width, height);
        }
    }
}

glib::wrapper! {
    pub struct Lane(ObjectSubclass<imp::Lane>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

glib::wrapper! {
    pub struct Lanes(ObjectSubclass<imp::Lanes>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Lanes {
    pub fn new() -> Self {
        let lanes: Self = glib::Object::builder().property("vexpand", true).property("hexpand", true).build();
        lanes.add_css_class("content");
        lanes
    }

    fn set_up(&self) {
        let rest = super::widgets::fixed(12, &["caption"]);
        rest.set_parent(self);
        let _ = self.imp().rest.set(rest);
        let motion = gtk::EventControllerMotion::new();
        let lanes = self.downgrade();
        let point = move |place: Option<(f64, f64)>| {
            if let Some(lanes) = lanes.upgrade() {
                lanes.point_at(place.and_then(|(x, y)| lanes.lane_at(x, y)));
            }
        };
        let (moves, leaves) = (point.clone(), point.clone());
        motion.connect_enter(move |_, x, y| point(Some((x, y))));
        motion.connect_motion(move |_, x, y| moves(Some((x, y))));
        motion.connect_leave(move |_| leaves(None));
        self.add_controller(motion);
    }

    fn lane_at(&self, x: f64, y: f64) -> Option<usize> {
        let picked = self.pick(x, y, gtk::PickFlags::DEFAULT)?;
        self.imp().lanes.borrow().iter().position(|lane| *lane == picked)
    }

    fn point_at(&self, row: Option<usize>) {
        let own = self.imp();
        if own.pointed.replace(row) != row {
            self.open();
        }
    }

    /// Lets the rows say everything that should.
    fn open(&self) {
        let own = self.imp();
        for (at, lane) in own.lanes.borrow().iter().enumerate() {
            lane.set_open(own.is_detailed.get() || own.pointed.get() == Some(at));
        }
    }

    fn arrange(&self, width: i32, height: i32) {
        let own = self.imp();
        let (columns, rows, pitch) = grid(width, height);
        own.room.set(columns * rows);
        let gap = px(SPACE.1);
        let wide = (width - gap * (columns as i32 - 1)) / columns as i32;
        for (at, lane) in own.lanes.borrow().iter().enumerate() {
            let is_visible = at < own.room.get();
            lane.set_child_visible(is_visible);
            if is_visible {
                let (left, top) = ((at / rows) as i32 * (wide + gap), (at % rows) as i32 * pitch);
                let _ = lane.measure(Orientation::Horizontal, -1);
                lane.size_allocate(&gtk::Allocation::new(left, top, wide, pitch - px(SPACE.0)), -1);
            }
        }
        if let Some(rest) = own.rest.get() {
            let tall = px(REST);
            let _ = rest.measure(Orientation::Horizontal, -1);
            rest.size_allocate(&gtk::Allocation::new(0, height - tall, width, tall), -1);
        }
    }

    /// Many times in a second bars grow and letters look for their place. Everything that somebody reads only changes
    /// when `reads` is set, together with all the other numbers of the page.
    pub fn show(&self, state: &State, is_detailed: bool, reads: bool) {
        let own = self.imp();
        let now = Instant::now();
        if own.lanes.borrow().len() < own.room.get() {
            own.lanes.borrow_mut().resize_with(own.room.get(), || {
                let lane = Lane::default();
                lane.set_parent(self);
                lane
            });
        }
        if own.is_detailed.replace(is_detailed) != is_detailed {
            self.open();
        }
        let mut seats = own.seats.borrow_mut();
        seats.resize(own.room.get());
        if reads {
            seats.count(&state.items, now);
        }
        seats.fill(&state.items, now);
        for (at, lane) in own.lanes.borrow().iter().enumerate() {
            let shown = seats.get(at).and_then(|seat| Some((seat, state.items.get(seat.item)?)));
            if let Some((seat, item)) = shown {
                lane.show(seat, item, seats.is_over(at), state, reads);
            }
        }
        if let Some(rest) = own.rest.get().filter(|_| reads) {
            let left = seats.left_over(&state.items);
            rest.set_text((left > 0).then(|| format!("and {left} more")).as_deref());
        }
    }
}

/// Columns, rows and the height of a row with its space.
fn grid(width: i32, height: i32) -> (usize, usize, i32) {
    let columns = ((width + px(SPACE.1)) / (px(COLUMN) + px(SPACE.1))).clamp(1, 2);
    let height = (height - px(REST)).max(px(PITCH.0));
    let rows = (height / px(PITCH.0)).max(1);
    (columns as usize, rows as usize, (height / rows).min(px(PITCH.1)))
}

impl Default for Lane {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl Lane {
    fn set_open(&self, is_open: bool) {
        if self.imp().is_open.replace(is_open) != is_open {
            self.queue_draw();
        }
    }

    fn show(&self, seat: Seat, item: &Item, is_over: bool, state: &State, reads: bool) {
        let own = self.imp();
        let is_new = own.since.replace(Some(seat.since)) != Some(seat.since);
        if is_new || reads {
            let words = Words::of(item, is_over, state);
            if is_new || words.is_over != own.words.borrow().is_over {
                let about = if is_over { words.more.as_str() } else { "in progress" };
                let text = format!("{} {}, {about}", words.name, words.version);
                self.update_property(&[gtk::accessible::Property::Label(&text)]);
            }
            if *own.words.borrow() != words {
                own.words.replace(words);
                self.queue_draw();
            }
        }
        // Less than a pixel is nothing that anybody would see.
        let part = if is_over { 1.0 } else { item.fraction() };
        let is_moving = (part - own.part.get()).abs() * f64::from(self.width()) >= 1.0;
        if is_new || is_moving || (is_over && own.part.get() < 1.0) {
            own.part.set(part);
            self.queue_draw();
        }
        if self.known() < 1.0 {
            self.queue_draw();
        }
    }

    /// How much of its name is known.
    fn known(&self) -> f64 {
        match self.imp().since.get() {
            Some(since) if look().animations => since.elapsed().as_secs_f64() / DECODES,
            _ => 1.0,
        }
    }

    fn layouts(&self) -> &imp::Layouts {
        self.imp().layouts.get_or_init(|| {
            let layout = |family: Option<&str>, size: f32| {
                let layout = self.create_pango_layout(None);
                let mut font = self.pango_context().font_description().unwrap_or_default();
                if let Some(family) = family {
                    font.set_family(family);
                }
                font.set_absolute_size(f64::from(pxf(size)).round() * f64::from(pango::SCALE));
                layout.set_font_description(Some(&font));
                layout.set_ellipsize(pango::EllipsizeMode::End);
                layout.set_single_paragraph_mode(true);
                layout
            };
            imp::Layouts { name: layout(None, BODY), small: layout(Some("monospace"), CAPTION) }
        })
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let own = self.imp();
        let words = own.words.borrow();
        if words.name.is_empty() {
            return;
        }
        let (look, known) = (look(), self.known());
        let palette = &look.palette;
        let (light, filled) = if words.is_over && !words.has_failed { PAST } else { (1.0, 1.0) };
        let imp::Layouts { name, small } = self.layouts();
        let apart = pxf(APART).round();
        let base = |layout: &pango::Layout| layout.baseline() as f32 / pango::SCALE as f32;
        let write = |layout: &pango::Layout, text: &str, (x, y): (f32, f32), room: f32, color: gtk::gdk::RGBA| {
            layout.set_text(text);
            layout.set_width((room as i32).max(1) * pango::SCALE);
            snapshot.save();
            snapshot.translate(&graphene::Point::new(x, y.round()));
            snapshot.append_layout(layout, &color);
            snapshot.restore();
            layout.pixel_size().0 as f32
        };
        let measure = |layout: &pango::Layout, text: &str| {
            layout.set_text(text);
            layout.set_width(-1);
            layout.pixel_size()
        };
        // All words of the first line stand on the same line.
        let (_, tall) = measure(name, &words.name);
        let below = base(name) - {
            measure(small, "0");
            base(small)
        };
        let quiet = palette.on_surface_variant.rgba(light);

        let detail = if own.is_open.get() { &words.more } else { &words.detail };
        let (wide, _) = measure(small, detail);
        let mut end = self.width() as f32 - wide as f32;
        let color = if words.has_failed { palette.error.rgba(1.0) } else { quiet };
        write(small, detail, (end, below), wide as f32 + 1.0, color);
        if words.is_over && !words.has_failed {
            let side = pxf(CAPTION).round();
            end -= side + apart / 2.0;
            check(snapshot, (end, ((tall as f32 - side) / 2.0).round()), side, &quiet);
        }

        let spell = |text: &str| if known < 1.0 { decoded(text, known) } else { text.to_string() };
        let room = end - apart;
        let taken = write(name, &spell(&words.name), (0.0, 0.0), room, palette.on_surface.rgba(light)) + apart;
        if !words.version.is_empty() && room - taken > pxf(24.0) {
            write(small, &spell(&words.version), (taken, below), room - taken, quiet);
        }

        let (top, room) = ((tall as f32 + pxf(2.0)).round(), self.width() as f32);
        if let Some(said) = &words.said {
            write(small, said, (0.0, top), room, palette.on_surface_variant.rgba(light * 0.8));
        } else {
            let (bar, top) = (pxf(BAR).round(), top + pxf(6.0).round());
            let radius = bar / 2.0 * look.corners.min(1.0);
            let fill = |wide: f32, color: gtk::gdk::RGBA| {
                let area = graphene::Rect::new(0.0, top, wide, bar);
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(area, radius));
                snapshot.append_color(&color, &area);
                snapshot.pop();
            };
            fill(room, palette.surface_highest.rgba(1.0));
            let part = (own.part.get() as f32 * room).round();
            if part > 0.0 {
                fill(part.max(bar), palette.surface_highest.mix(palette.primary, filled).rgba(1.0));
            }
        }
    }
}

/// The sign for what is done.
fn check(snapshot: &gtk::Snapshot, (x, y): (f32, f32), side: f32, color: &gtk::gdk::RGBA) {
    thread_local! {
        static CHECK: gsk::Path = gsk::Path::parse(icon_path("check")).expect("icon paths are valid");
    }
    let stroke = gsk::Stroke::new(2.2);
    stroke.set_line_cap(gsk::LineCap::Round);
    stroke.set_line_join(gsk::LineJoin::Round);
    snapshot.save();
    snapshot.translate(&graphene::Point::new(x, y));
    snapshot.scale(side / 24.0, side / 24.0);
    CHECK.with(|path| snapshot.append_stroke(path, &stroke, color));
    snapshot.restore();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_fill_the_pane() {
        assert_eq!(grid(330, 100), (1, 1, 60));
        assert_eq!(grid(330, 340), (1, 6, 53));
        assert_eq!((grid(627, 340).0, grid(628, 340).0, grid(2000, 340).0), (1, 2, 2));
        // Without room there is still one.
        assert_eq!(grid(0, 0), (1, 1, 52));
    }

    #[test]
    fn rows_say_less_than_they_know() {
        let state = State::default();
        let mut item = Item { name: "mpv".into(), state: ItemState::Active, size: 900, ..Item::default() };
        (item.arrived, item.to_arrive) = (1_100_000, 2_000_000);
        let words = |item: &Item, is_over| {
            let words = Words::of(item, is_over, &state);
            (words.detail, words.more)
        };
        assert_eq!(words(&item, false), ("55 %".into(), "1.1 of 2.0 MB   55 %".into()));
        assert_eq!(words(&item, true), ("Done".into(), "2.0 MB  Done".into()));
        (item.kind, item.phase) = (ItemKind::Build, "Compiling");
        assert_eq!(words(&item, false).0, "Compiling  0 s");
        item.state = ItemState::Failed;
        assert_eq!(words(&item, true).0, "Failed");
    }
}
