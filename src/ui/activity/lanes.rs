//! What is being loaded and built right now. Every package has a row with two lines, all of them equally tall, in as many
//! rows and columns as there is room for. Nothing in here changes its size, so a job with a thousand packages never makes
//! the window measure itself again.

use std::{
    cell::{Cell, OnceCell, RefCell},
    time::Instant,
};

use gtk::{Orientation, gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};

use super::{
    super::{
        logo::decoded,
        look,
        style::CAPTION,
        widgets::{fixed, px, pxf},
        words,
    },
    names::DECODES,
    pen::{self, APART, Pen, Size},
    seats::{Seat, Seats},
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
/// So many rows can still be read at once, and with fewer than these a pane would look empty.
const FEW: usize = 6;
const LEAST: usize = 3;
const BAR: f32 = 4.0;
/// Which part of its way a bar goes with every beat, so that it arrives before the words change again.
const GLIDES: f64 = 0.35;
/// How much light a package has that is done, and its bar.
const PAST: (f32, f32) = (0.42, 0.3);

/// What a row says about its package. Everything in it is ready to be drawn.
#[derive(Clone, Debug, Default, PartialEq)]
struct Words {
    name: String,
    version: String,
    /// Where it stands, and what only somebody wants to know who looks closer.
    detail: String,
    more: String,
    /// The last thing that a build said. A download has a bar instead.
    said: Option<String>,
    is_over: bool,
    has_failed: bool,
}

impl Words {
    fn of(item: &Item, is_over: bool, state: &State) -> Self {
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
        (words.detail, words.more) = if item.kind == ItemKind::Build {
            words.said = Some(item.said.clone());
            let phase = if item.phase.is_empty() { "Building" } else { item.phase };
            let spent = item.took.or_else(|| item.since.map(|since| since.elapsed())).unwrap_or_default();
            match end {
                Some(end) => (end.into(), duration(spent)),
                None => {
                    let usual = state.past.build(item).filter(|usual| usual.as_secs() > 0);
                    let usual = usual.map(|usual| format!("Usually {}", duration(usual)));
                    (format!("{phase}  {}", duration(spent)), usual.unwrap_or_default())
                }
            }
        } else {
            match (end, item.weight()) {
                (Some(end), 0) => (end.into(), String::new()),
                (Some(end), size) => (end.into(), words::size(size)),
                (None, 0) => ("Starting".into(), String::new()),
                (None, size) => {
                    let arrived = if item.to_arrive > 0 { item.arrived } else { item.done };
                    // The place for the percent is always as wide.
                    let part = (item.fraction() * 100.0).floor();
                    (format!("{part:>3} %"), words::share(arrived, size))
                }
            }
        };
        words
    }
}

mod imp {
    use super::*;

    /// One package.
    #[derive(Default)]
    pub struct Lane {
        pub(super) words: RefCell<Words>,
        /// How much of a download is here, as the words say it, and how far the bar is on its way there.
        pub(super) part: Cell<f64>,
        pub(super) bar: Cell<f64>,
        pub(super) since: Cell<Option<Instant>>,
        /// Whether it says everything.
        pub(super) is_open: Cell<bool>,
        pub(super) pen: OnceCell<Pen>,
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
        /// More rows than this would be more than anybody wants to read.
        pub(super) most: Cell<usize>,
        /// The most packages at once so far. The pane grows with them, and never gets smaller again.
        pub(super) seen: Cell<usize>,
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
                // A few rows ask for what they need, and all others take what they get.
                let rows = self.seen.get().max(LEAST).min(self.most.get()).min(FEW) as i32;
                (px(PITCH.0), px(PITCH.1) * rows.max(1) + px(REST), -1, -1)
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

    /// Shows at most so many rows, below each other. Without a limit they fill the pane, in two columns if it is wide.
    pub fn set_most(&self, most: Option<usize>) {
        let most = most.unwrap_or(usize::MAX);
        if self.imp().most.replace(most) != most {
            self.set_vexpand(most == usize::MAX);
            self.queue_resize();
        }
    }

    fn set_up(&self) {
        let rest = fixed(12, &["caption"]);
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
        self.follow_keys();
    }

    /// Tab goes to the rows as a whole, and the arrows from one to the next.
    fn follow_keys(&self) {
        self.set_focusable(true);
        let (focus, keys) = (gtk::EventControllerFocus::new(), gtk::EventControllerKey::new());
        let to = |choose: fn(Option<usize>, usize) -> Option<usize>| {
            let lanes = self.downgrade();
            move || {
                let Some(lanes) = lanes.upgrade() else { return false };
                let (now, count) = (lanes.imp().pointed.get(), lanes.imp().seats.borrow().taken());
                let next = choose(now, count);
                lanes.point_at(next);
                lanes.mark(next);
                next != now
            }
        };
        let (enter, leave) = (to(|now, count| now.or((count > 0).then_some(0))), to(|_, _| None));
        let up = to(|now, _| now.map(|at| at.saturating_sub(1)));
        let down = to(|now, count| (count > 0).then(|| now.map_or(0, |at| (at + 1).min(count - 1))));
        focus.connect_enter(move |_| _ = enter());
        focus.connect_leave(move |_| _ = leave());
        keys.connect_key_pressed(move |_, key, _, _| {
            let has_moved = match key {
                gdk::Key::Up => up(),
                gdk::Key::Down => down(),
                _ => false,
            };
            if has_moved { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        self.add_controller(focus);
        self.add_controller(keys);
    }

    /// Shows which row the keyboard is at.
    fn mark(&self, row: Option<usize>) {
        for (at, lane) in self.imp().lanes.borrow().iter().enumerate() {
            if row == Some(at) { lane.add_css_class("chosen") } else { lane.remove_css_class("chosen") }
        }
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
        let (columns, rows, pitch) = grid(width, height, own.most.get());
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

    /// Says how many packages are worked on, so that all of them get a row if there may be as many.
    pub fn expect(&self, busy: usize) {
        let own = self.imp();
        if own.seen.replace(busy.max(own.seen.get())) < busy.min(own.most.get()) {
            self.queue_resize();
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
                lane.set_open(is_detailed);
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
fn grid(width: i32, height: i32, most: usize) -> (usize, usize, i32) {
    let is_free = most > FEW;
    let columns = if is_free { ((width + px(SPACE.1)) / (px(COLUMN) + px(SPACE.1))).clamp(1, 2) } else { 1 };
    let height = (height - px(REST)).max(px(PITCH.0));
    let rows = ((height / px(PITCH.0)).max(1) as usize).min(most.max(1));
    (columns as usize, rows, (height / rows as i32).min(px(PITCH.1)))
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
                let about = if is_over { words.detail.as_str() } else { "in progress" };
                let text = format!("{} {}, {about}", words.name, words.version);
                self.update_property(&[gtk::accessible::Property::Label(&text)]);
            }
            if *own.words.borrow() != words {
                own.words.replace(words);
                self.queue_draw();
            }
            own.part.set(if is_over { 1.0 } else { item.fraction() });
        }
        // What is done is full at once. Everything else would look like a mistake.
        if is_new || is_over || !look().animations {
            own.bar.set(own.part.get());
        }
        let away = own.part.get() - own.bar.get();
        if away != 0.0 {
            // Less than a pixel is nothing that anybody would see.
            let is_there = away.abs() * f64::from(self.width()) < 1.0;
            own.bar.set(if is_there { own.part.get() } else { own.bar.get() + away * GLIDES });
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

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let own = self.imp();
        let words = own.words.borrow();
        if words.name.is_empty() {
            return;
        }
        let (look, known) = (look(), self.known());
        let palette = &look.palette;
        let (light, filled) = if words.is_over && !words.has_failed { PAST } else { (1.0, 1.0) };
        let pen = own.pen.get_or_init(|| Pen::new(self));
        let write = |size: Size, text: &str, place: (f32, f32), room: f32, color: gdk::RGBA| {
            pen.write(snapshot, size, text, place, room, color)
        };
        let apart = pxf(APART).round();
        let (_, tall) = pen.measure(Size::Name, &words.name);
        let quiet = palette.on_surface_variant.rgba(light);

        let (wide, _) = pen.measure(Size::Small, &words.detail);
        let mut end = self.width() as f32 - wide;
        let color = if words.has_failed { palette.error.rgba(1.0) } else { quiet };
        write(Size::Small, &words.detail, (end, 0.0), wide + 1.0, color);
        if words.is_over && !words.has_failed {
            let side = pxf(CAPTION).round();
            end -= side + apart / 2.0;
            pen::check(snapshot, (end, ((tall - side) / 2.0).round()), side, &quiet);
        }
        if own.is_open.get() && !words.more.is_empty() {
            let (wide, _) = pen.measure(Size::Small, &words.more);
            end -= wide + 1.5 * apart;
            write(Size::Small, &words.more, (end, 0.0), wide + 1.0, quiet);
        }

        let spell = |text: &str| if known < 1.0 { decoded(text, known) } else { text.to_string() };
        let room = end - apart;
        let taken =
            write(Size::Name, &spell(&words.name), (0.0, 0.0), room, palette.on_surface.rgba(light)) + apart;
        if !words.version.is_empty() && room - taken > pxf(24.0) {
            write(Size::Small, &spell(&words.version), (taken, 0.0), room - taken, quiet);
        }

        let (top, room) = ((tall + pxf(2.0)).round(), self.width() as f32);
        if let Some(said) = &words.said {
            write(Size::Small, said, (0.0, top), room, palette.on_surface_variant.rgba(light * 0.8));
        } else {
            // Both kinds of rows end at the same height, so that the space between them is the same.
            let bar = pxf(BAR).round();
            let top = top + (pen.base(Size::Name) - bar).round();
            let radius = bar / 2.0 * look.corners.min(1.0);
            let fill = |wide: f32, color: gdk::RGBA| {
                let area = graphene::Rect::new(0.0, top, wide, bar);
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(area, radius));
                snapshot.append_color(&color, &area);
                snapshot.pop();
            };
            fill(room, palette.surface_highest.rgba(1.0));
            let part = (own.bar.get() as f32 * room).round();
            if part > 0.0 {
                fill(part.max(bar), palette.surface_highest.mix(palette.primary, filled).rgba(1.0));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_fill_the_pane() {
        let free = |width: i32, height: i32| grid(width, height, usize::MAX);
        assert_eq!(free(330, 100), (1, 1, 60));
        assert_eq!(free(330, 340), (1, 6, 53));
        assert_eq!((free(627, 340).0, free(628, 340).0, free(2000, 340).0), (1, 2, 2));
        // Without room there is still one.
        assert_eq!(free(0, 0), (1, 1, 52));
        assert_eq!((grid(900, 900, 6), grid(900, 200, 3)), ((1, 6, 60), (1, 3, 60)));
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
        assert_eq!(words(&item, false), (" 55 %".into(), "1.1 of 2.0 MB".into()));
        assert_eq!(words(&item, true), ("Done".into(), "2.0 MB".into()));
        (item.kind, item.phase) = (ItemKind::Build, "Compiling");
        assert_eq!(words(&item, false), ("Compiling  0 s".into(), String::new()));
        (item.version, item.state) = ("0.42".into(), ItemState::Failed);
        assert_eq!(words(&item, true).0, "Failed");
    }
}
