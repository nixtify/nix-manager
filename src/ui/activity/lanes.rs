//! What is being loaded and built right now. Every package has a row with two lines, all of them equally tall, in as many
//! rows and columns as there is room for. Nothing in here changes its size, so a job with a thousand packages never makes
//! the window measure itself again.

use std::{
    cell::{Cell, OnceCell, RefCell},
    time::Instant,
};

use gtk::{Orientation, gdk, glib, prelude::*, subclass::prelude::*};

use super::{
    super::{
        motion,
        motion::Motor,
        widgets::{px, pxf},
    },
    arrival::DOWN,
    lane::{Lane, TALL, WIDE, Words},
    pen::{Ghost, moved},
    phrase::Phrase,
    seats::Seats,
};
use crate::engine::live::State;

/// Space below a row. What is left over goes between the rows, up to the second one. The last one is between columns.
const SPACE: (f32, f32, f32) = (12.0, 20.0, 28.0);
/// Room for the words about packages without a row.
const REST: f32 = 20.0;
/// So many rows can still be read at once, and with fewer than these a pane would look empty.
const FEW: usize = 6;
const LEAST: usize = 3;
/// A row that takes the place of another one waits until that is nearly gone, in seconds.
const AFTER: f64 = 0.1;
/// How soft the spring is that moves a row up, and what is less than half a pixel for it.
const PULL: f64 = 170.0;
const BOUNCE: f64 = 0.2;
const NEAR: f64 = 0.007;

/// Where the rows stand.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Grid {
    columns: usize,
    rows: usize,
    /// Height of a row with its space, and width of a column.
    pitch: i32,
    wide: i32,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Lanes {
        /// In the order of their rows.
        pub(super) lanes: RefCell<Vec<Lane>>,
        pub(super) seats: RefCell<Seats>,
        pub(super) grid: Cell<Grid>,
        pub(super) ghosts: RefCell<Vec<Ghost>>,
        /// More rows than this would be more than anybody wants to read.
        pub(super) most: Cell<usize>,
        /// The most packages at once so far. The pane grows with them, and never gets smaller again.
        pub(super) seen: Cell<usize>,
        pub(super) rest: OnceCell<Phrase>,
        pub(super) is_detailed: Cell<bool>,
        /// The row that the mouse or the keyboard is at.
        pub(super) pointed: Cell<Option<usize>>,
        /// What the rows say that are about to come in.
        pub(super) coming: RefCell<Vec<(usize, Instant, Words, f64)>>,
        pub(super) motor: OnceCell<Motor<super::Lanes>>,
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
                (0, px(WIDE), -1, -1)
            } else {
                // A few rows ask for what they need, and all others take what they get.
                let rows = self.seen.get().max(LEAST).min(self.most.get()).min(FEW) as i32;
                (px(TALL + SPACE.0), px(TALL + SPACE.1) * rows.max(1) + px(REST), -1, -1)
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
        let rest = Phrase::new(12, &["caption"]);
        rest.set_parent(self);
        let _ = self.imp().rest.set(rest);
        let _ = self.imp().motor.set(Motor::new(self, Self::move_on));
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
        let grid = Grid::of(width, height, own.most.get());
        own.grid.set(grid);
        for (at, lane) in own.lanes.borrow().iter().enumerate() {
            let is_visible = at < grid.room();
            lane.set_child_visible(is_visible);
            if is_visible {
                let (left, top) = grid.place(at);
                let _ = lane.measure(Orientation::Horizontal, -1);
                lane.size_allocate(&gtk::Allocation::new(left, top, grid.wide, px(TALL)), -1);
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

    /// Runs many times in a second. It says where everything goes, and the way there follows on its own.
    pub fn show(&self, state: &State, is_detailed: bool) {
        let (own, now, plays) = (self.imp(), Instant::now(), motion::may_play(self));
        let room = own.grid.get().room();
        if own.lanes.borrow().len() < room {
            own.lanes.borrow_mut().resize_with(room, || {
                let lane = Lane::default();
                lane.set_open(is_detailed);
                lane.insert_before(self, own.rest.get());
                lane
            });
        }
        if own.is_detailed.replace(is_detailed) != is_detailed {
            self.open();
        }
        let mut seats = own.seats.borrow_mut();
        seats.resize(room);
        if let Some(row) = seats.update(&state.items, now) {
            self.leave(row, plays);
        }
        let mut coming = own.coming.borrow_mut();
        coming.clear();
        for (at, lane) in own.lanes.borrow().iter().enumerate() {
            let shown = seats.get(at).and_then(|seat| Some((seat, state.items.get(seat.item)?)));
            let Some((seat, item)) = shown else {
                if !lane.is_empty() {
                    lane.clear();
                }
                continue;
            };
            let (words, part) = (Words::of(item, seat.is_over(now), state), item.fraction());
            if lane.is_for(Some(seat.since)) {
                lane.tell(words, part, now, plays);
            } else {
                coming.push((at, seat.since, words, part));
            }
        }
        drop(coming);
        drop(seats);
        if plays {
            own.motor.get().inspect(|motor| motor.wake());
        } else if self.take_in(now, false) {
            self.queue_draw();
        }
    }

    /// Says how many have no row. Whoever asks knows when that can be read.
    pub fn count(&self, state: &State) {
        let left = self.imp().seats.borrow().left_over(&state.items);
        if let Some(rest) = self.imp().rest.get() {
            rest.hurry();
            rest.say(if left > 0 { format!("and {left} more") } else { String::new() });
        }
    }

    /// Gives their rows to all whose turn it is, and says whether there were any.
    fn take_in(&self, now: Instant, plays: bool) -> bool {
        let own = self.imp();
        let mut coming = own.coming.borrow_mut();
        let count = coming.len();
        coming.retain(|(row, since, words, part)| {
            let lanes = own.lanes.borrow();
            let Some(lane) = lanes.get(*row).filter(|_| *since <= now) else { return true };
            let waits = if lane.is_empty() { 0.0 } else { AFTER };
            if plays {
                self.let_go(*row, lane);
            }
            lane.take(words.clone(), *part, *since, waits);
            lane.place().jump(*row as f64);
            if !plays {
                lane.settle();
            }
            false
        });
        coming.len() < count
    }

    /// Lets what is in a row fade away there.
    fn let_go(&self, row: usize, lane: &Lane) {
        let (own, grid) = (self.imp(), self.imp().grid.get());
        if row < grid.room() && lane.entrance().light() > 0.0 {
            let (left, top) = grid.place(row);
            let ghost = lane.picture().map(|node| Ghost::new(node, (f64::from(left), f64::from(top))));
            own.ghosts.borrow_mut().extend(ghost);
        }
    }

    /// The package in this row is done, and nobody waits for it. All rows below move up by one.
    fn leave(&self, row: usize, plays: bool) {
        let (own, grid) = (self.imp(), self.imp().grid.get());
        {
            let mut lanes = own.lanes.borrow_mut();
            let lane = lanes.remove(row);
            if plays {
                self.let_go(row, &lane);
            }
            lane.clear();
            lane.insert_before(self, own.rest.get());
            lanes.insert(grid.room() - 1, lane);
            for (at, lane) in lanes.iter().enumerate().skip(row) {
                if !plays {
                    lane.place().jump(at as f64);
                } else if (at + 1) % grid.rows == 0 && !lane.is_empty() {
                    // The way to the other column is too far to glide there.
                    self.let_go(at + 1, lane);
                    lane.enter(AFTER);
                    lane.place().jump(at as f64);
                }
            }
        }
        self.queue_allocate();
        self.open();
        self.mark(own.pointed.get().filter(|_| self.has_focus()));
    }

    fn move_on(&self, seconds: f64) -> bool {
        let (own, now) = (self.imp(), Instant::now());
        let mut changes = self.take_in(now, true);
        let mut moves = !own.coming.borrow().is_empty();
        for (at, lane) in own.lanes.borrow().iter().enumerate().filter(|(_, lane)| !lane.is_empty()) {
            let (goal, place) = (at as f64, lane.place());
            let is_on_way = !lane.entrance().is_over() || place.at() != goal;
            lane.entrance().step(seconds);
            place.step(goal, seconds, PULL, BOUNCE);
            if place.is_near(goal, NEAR) {
                place.jump(goal);
            }
            changes |= is_on_way;
            moves |= lane.step(seconds, now) || is_on_way;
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

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let own = self.imp();
        own.ghosts.borrow().iter().for_each(|ghost| ghost.show(self, snapshot));
        for (at, lane) in own.lanes.borrow().iter().enumerate().filter(|(_, lane)| lane.is_child_visible()) {
            // It has its place already, and is only drawn on the way there.
            let far = (lane.place().at() - at as f64) * f64::from(own.grid.get().pitch);
            let entrance = lane.entrance();
            let below = far + entrance.away() * DOWN * f64::from(pxf(1.0));
            moved(self, snapshot, (0.0, below), entrance.light(), |snapshot| {
                self.snapshot_child(lane, snapshot)
            });
        }
        if let Some(rest) = own.rest.get() {
            self.snapshot_child(rest, snapshot);
        }
    }
}

impl Grid {
    fn of(width: i32, height: i32, most: usize) -> Self {
        let (is_free, gap) = (most > FEW, px(SPACE.2));
        let columns = if is_free { ((width + gap) / (px(WIDE) + gap)).clamp(1, 2) } else { 1 };
        let least = px(TALL + SPACE.0);
        let height = (height - px(REST)).max(least);
        let rows = ((height / least).max(1) as usize).min(most.max(1));
        Self {
            columns: columns as usize,
            rows,
            pitch: (height / rows as i32).min(px(TALL + SPACE.1)),
            wide: (width - gap * (columns - 1)) / columns,
        }
    }

    /// How many packages there is room for.
    fn room(self) -> usize {
        self.columns * self.rows
    }

    fn place(self, row: usize) -> (i32, i32) {
        let (column, row) = (row / self.rows.max(1), row % self.rows.max(1));
        (column as i32 * (self.wide + px(SPACE.2)), row as i32 * self.pitch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_fill_the_pane() {
        let grid = |width: i32, height: i32, most: usize| {
            let grid = Grid::of(width, height, most);
            (grid.columns, grid.rows, grid.pitch)
        };
        let free = |width: i32, height: i32| grid(width, height, usize::MAX);
        assert_eq!(free(330, 100), (1, 1, 60));
        assert_eq!(free(330, 340), (1, 6, 53));
        assert_eq!((free(627, 340).0, free(628, 340).0, free(2000, 340).0), (1, 2, 2));
        // Without room there is still one.
        assert_eq!(free(0, 0), (1, 1, 52));
        assert_eq!((grid(900, 900, 6), grid(900, 200, 3)), ((1, 6, 60), (1, 3, 60)));
    }

    #[test]
    fn the_second_column_begins_at_the_top() {
        let grid = Grid::of(628, 340, usize::MAX);
        assert_eq!((grid.room(), grid.place(0), grid.place(5)), (12, (0, 0), (0, 265)));
        assert_eq!(grid.place(6), (328, 0));
    }
}
