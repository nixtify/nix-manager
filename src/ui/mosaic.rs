//! A page made of modules: parts of different sizes in one grid, with the same gaps and flush edges. How they stand is
//! written down as a small map for each width, so another arrangement is only another map.

use std::{
    cell::{Cell, RefCell},
    ops::Range,
};

use gtk::{Orientation, glib, graphene, gsk, prelude::*, subclass::prelude::*};

use super::{
    look,
    motion::{self, Spring},
    widgets::{px, pxf},
};

/// One arrangement. Every module has a letter, and takes the rectangle that its letters fill. All columns are equally
/// wide, rows are as tall as what is in them.
///
/// A capital letter is the same module, but there it takes the room that is left, and gets by with its least height.
/// At a `*` only one of all the modules that have no place of their own is seen, see `choose`.
///
/// Drawings are happy with any height. A map for them has a number behind each row, as in "aab 340": its share of the
/// whole height. A row only gets more than that if what is in it needs more. One with a 0 takes just what it needs.
pub struct Plan {
    /// The least width of the grid that this is for, at 100%. The first plan that fits is used, so the widest comes
    /// first and the last one starts at 0.
    pub from: f32,
    pub map: &'static [&'static str],
}

struct Part {
    letter: char,
    widget: gtk::Widget,
    /// How far it has arrived.
    arrived: Spring,
    /// Where it is, and where it was before the others got another map. Nothing while it has no place.
    now: Cell<Option<Field>>,
    before: Cell<Option<Field>>,
}

impl Part {
    /// By how much its size changes on the way to another map.
    fn change(&self) -> f64 {
        let area = |field: &Cell<Option<Field>>| field.get().map(|[_, _, width, height]| width * height);
        let change =
            area(&self.now).zip(area(&self.before)).map_or(1.0, |(now, before)| now / before.max(1.0));
        change.max(1.0 / change.max(f64::MIN_POSITIVE))
    }
}

/// Left, top, width and height.
type Field = [f64; 4];

type Map = &'static [&'static str];

/// Where a part is: columns and rows.
pub type Place = (Range<usize>, Range<usize>);

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Air(pub(super) Cell<(i32, i32)>);

    #[glib::object_subclass]
    impl ObjectSubclass for Air {
        const NAME: &'static str = "NixManagerAir";
        type Type = super::Air;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Air {}

    impl WidgetImpl for Air {
        fn measure(&self, orientation: Orientation, _: i32) -> (i32, i32, i32, i32) {
            let (least, wanted) = if orientation == Orientation::Vertical { self.0.get() } else { (0, 0) };
            (least, wanted, -1, -1)
        }
    }

    #[derive(Default)]
    pub struct Rows {
        /// So many are there in any case.
        pub(super) least: Cell<usize>,
        /// It asks for so many, if that is more.
        pub(super) wanted: Cell<usize>,
        pub(super) gap: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Rows {
        const NAME: &'static str = "NixManagerRows";
        type Type = super::Rows;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Rows {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Rows {
        fn measure(&self, orientation: Orientation, size: i32) -> (i32, i32, i32, i32) {
            let mut sizes = self.obj().list().map(|row| row.measure(orientation, size).1);
            if orientation == Orientation::Horizontal {
                return (0, sizes.max().unwrap_or(0), -1, -1);
            }
            let (least, wanted) = (self.least.get(), self.wanted.get());
            let mut sum =
                |count: usize| sizes.by_ref().take(count).map(|tall| tall + self.gap.get()).sum::<i32>();
            let (first, more) = (sum(least), sum(wanted.saturating_sub(least)));
            let tall = |sum: i32| (sum - self.gap.get()).max(0);
            (tall(first), tall(first + more), -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            let mut top = 0;
            for row in self.obj().list() {
                let (_, tall, ..) = row.measure(Orientation::Vertical, width);
                let fits = top + tall <= height;
                row.set_child_visible(fits);
                if fits {
                    row.size_allocate(&gtk::Allocation::new(0, top, width, tall), -1);
                }
                top += tall + self.gap.get();
            }
        }
    }

    #[derive(Default)]
    pub struct Mosaic {
        pub(super) plans: Cell<&'static [Plan]>,
        /// The one for places with much height, and the least height of those as a part of their width.
        pub(super) tall: Cell<Option<(&'static Plan, f64)>>,
        pub(super) gap: Cell<f32>,
        pub(super) parts: RefCell<Vec<Part>>,
        /// The one that is seen at the `*`.
        pub(super) chosen: Cell<Option<char>>,
        /// Seconds since the parts began to arrive.
        pub(super) passed: Cell<f64>,
        pub(super) arrives: Cell<bool>,
        /// How far everything has come on the way from one map to another one.
        pub(super) moved: Spring,
        pub(super) moves: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Mosaic {
        const NAME: &'static str = "NixManagerMosaic";
        type Type = super::Mosaic;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("mosaic");
        }
    }

    impl ObjectImpl for Mosaic {
        fn dispose(&self) {
            for part in self.parts.take() {
                part.widget.unparent();
            }
        }
    }

    impl WidgetImpl for Mosaic {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn compute_expand(&self, wide: &mut bool, tall: &mut bool) {
            for part in &*self.parts.borrow() {
                *wide |= part.widget.compute_expand(Orientation::Horizontal);
                *tall |= part.widget.compute_expand(Orientation::Vertical);
            }
        }

        fn measure(&self, orientation: Orientation, size: i32) -> (i32, i32, i32, i32) {
            let own = self.obj();
            if orientation == Orientation::Horizontal {
                let least = own.least_width();
                return (least, least, -1, -1);
            }
            let width = if size < 0 { own.width().max(own.least_width()) } else { size };
            if let Some(shares) = shares(own.map(width)) {
                let least = own.least_height(width, &shares);
                return (least, least, -1, -1);
            }
            let (least, wanted) = own.height_of(own.map(width), width);
            (least, wanted, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            self.obj().arrange(width, height);
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let parts = self.parts.borrow();
            let mut parts: Vec<&Part> = parts.iter().filter(|part| part.widget.is_visible()).collect();
            if self.moves.get() {
                // The one that grows or shrinks most is on its way over the others.
                parts.sort_by(|one, other| one.change().total_cmp(&other.change()));
            }
            parts.iter().for_each(|part| self.obj().snapshot_child(&part.widget, snapshot));
        }
    }
}

glib::wrapper! {
    pub struct Mosaic(ObjectSubclass<imp::Mosaic>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

glib::wrapper! {
    /// Nothing but height: the least there has to be, and what is taken where there is room. Lines of a list with this
    /// beside them move apart in a tall window.
    pub struct Air(ObjectSubclass<imp::Air>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

glib::wrapper! {
    /// Rows below each other, as many as there is room for. The others are left out as a whole.
    pub struct Rows(ObjectSubclass<imp::Rows>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Rows {
    /// `least` of them are there in any case.
    pub fn new(least: usize, gap: i32) -> Self {
        let rows: Self = glib::Object::new();
        rows.imp().least.set(least);
        rows.imp().gap.set(gap);
        rows
    }

    /// Asks for room for so many of them.
    pub fn wanting(self, count: usize) -> Self {
        self.imp().wanted.set(count);
        self
    }

    pub fn add(&self, row: &impl IsA<gtk::Widget>) {
        row.set_parent(self);
    }

    fn list(&self) -> impl Iterator<Item = gtk::Widget> + use<> {
        std::iter::successors(self.first_child(), gtk::Widget::next_sibling).filter(gtk::Widget::is_visible)
    }
}

impl Air {
    pub fn new((least, wanted): (f32, f32)) -> Self {
        let air: Self = glib::Object::new();
        air.imp().0.set((px(least), px(wanted)));
        air
    }
}

impl Mosaic {
    /// The gap is between columns and between rows.
    pub fn new(plans: &'static [Plan], gap: f32) -> Self {
        let mosaic: Self = glib::Object::new();
        mosaic.imp().plans.set(plans);
        mosaic.imp().gap.set(gap);
        mosaic.set_hexpand(true);
        mosaic
    }

    /// Takes this plan where there is enough height for it, and at least this part of the width. How much height it asks
    /// for stays the same.
    pub fn stack(&self, plan: &'static Plan, least: f64) {
        self.imp().tall.set(Some((plan, least)));
    }

    /// Puts a module in the place with this letter, instead of what was there. The keyboard goes through them in the
    /// order in which they came.
    pub fn put(&self, letter: char, widget: &impl IsA<gtk::Widget>) {
        let widget: &gtk::Widget = widget.upcast_ref();
        let mut parts = self.imp().parts.borrow_mut();
        if let Some(part) = parts.iter_mut().find(|part| part.letter == letter) {
            if part.widget != *widget {
                widget.insert_after(self, Some(&part.widget));
                widget.set_opacity(part.widget.opacity());
                part.widget.unparent();
                part.widget = widget.clone();
            }
        } else {
            widget.insert_before(self, gtk::Widget::NONE);
            let arrived = Spring::default();
            arrived.jump(1.0);
            let (now, before) = (Cell::default(), Cell::default());
            parts.push(Part { letter, widget: widget.clone(), arrived, now, before });
        }
    }

    /// Takes a module away. The others close the gap.
    pub fn take(&self, letter: char) {
        let mut parts = self.imp().parts.borrow_mut();
        if let Some(at) = parts.iter().position(|part| part.letter == letter) {
            parts.remove(at).widget.unparent();
        }
    }

    /// Says which module is seen where a map has a `*`.
    pub fn choose(&self, letter: char) {
        if self.imp().chosen.replace(Some(letter)) != Some(letter) {
            self.queue_resize();
        }
    }

    /// Takes other maps, and lets everything that is there go to its new place at once. What had no place before
    /// appears where it belongs.
    pub fn rearrange(&self, plans: &'static [Plan]) {
        let own = self.imp();
        if std::ptr::eq(own.plans.replace(plans), plans) {
            return;
        }
        self.queue_resize();
        if !look().animations || !self.is_mapped() {
            return;
        }
        for part in &*own.parts.borrow() {
            part.before.set(part.now.get());
            if part.now.get().is_none() {
                part.widget.set_opacity(0.0);
            }
        }
        own.moved.jump(0.0);
        if own.moves.replace(true) {
            return;
        }
        motion::run(self, |mosaic, seconds| {
            let own = mosaic.imp();
            let moves = own.moved.step(1.0, seconds, 260.0, 0.25);
            own.moves.set(moves);
            for part in &*own.parts.borrow() {
                motion::light_up(&part.widget, own.moved.at());
            }
            mosaic.queue_allocate();
            moves
        });
    }

    /// Lets all modules come in from below, one after another as people read them. Unlike `motion::rise`, this moves only
    /// the picture: the page keeps its size, and nothing beside a module has to make room for it.
    pub fn arrive(&self) {
        let own = self.imp();
        if !look().animations {
            return;
        }
        own.passed.set(0.0);
        for part in &*own.parts.borrow() {
            part.arrived.jump(0.0);
            part.widget.set_opacity(0.0);
        }
        if own.arrives.replace(true) {
            return;
        }
        motion::run(self, |mosaic, seconds| {
            let own = mosaic.imp();
            own.passed.set(own.passed.get() + seconds);
            let mut moves = false;
            let map = mosaic.map(mosaic.width());
            let corner = |(columns, rows): Place| (rows.start, columns.start);
            // What is not there has no turn.
            let mut corners = mosaic.visible(map, |_, place| corner(place));
            corners.sort_unstable();
            for part in &*own.parts.borrow() {
                let own_corner = mosaic.place(map, part.letter).map(corner);
                let turn = corners.partition_point(|other| Some(*other) < own_corner);
                if own.passed.get() < turn as f64 * 0.05 {
                    moves = true;
                    continue;
                }
                moves |= part.arrived.step(1.0, seconds, 190.0, 0.3);
                motion::light_up(&part.widget, part.arrived.at());
            }
            mosaic.queue_allocate();
            own.arrives.set(moves);
            moves
        });
    }

    fn map(&self, width: i32) -> Map {
        let plans = self.imp().plans.get();
        let fits = plans.iter().find(|plan| width >= px(plan.from)).or(plans.last());
        fits.map_or(&[], |plan| plan.map)
    }

    fn map_in(&self, width: i32, height: i32) -> Map {
        let fits = |(plan, least): &(&Plan, f64)| {
            width >= px(plan.from)
                && f64::from(height) >= f64::from(width) * least
                && height >= self.height_of(plan.map, width).0
        };
        self.imp().tall.get().filter(fits).map_or_else(|| self.map(width), |(plan, _)| plan.map)
    }

    /// The least and the wanted height of a map without fixed shares.
    fn height_of(&self, map: &[&str], width: i32) -> (i32, i32) {
        let (rows, _) = self.rows(map, width);
        let gaps = self.gaps(&rows);
        rows.iter().fold((gaps, gaps), |sum, row| (sum.0 + row.0, sum.1 + row.1))
    }

    fn gap(&self) -> i32 {
        px(self.imp().gap.get())
    }

    /// The space between all rows. Rows without anything in them have none.
    fn gaps(&self, rows: &[(i32, i32)]) -> i32 {
        self.gap() * (rows.iter().filter(|row| row.1 > 0).count() as i32 - 1).max(0)
    }

    /// Where every column begins and ends. Computed from the whole, so that rounding never adds up.
    fn side(&self, columns: &Range<usize>, count: usize, width: i32) -> (i32, i32) {
        let gap = f64::from(self.gap());
        let step = (f64::from(width) + gap) / count as f64;
        let start = (columns.start as f64 * step).round() as i32;
        let end = (columns.end as f64 * step - gap).round() as i32;
        (start, (end - start).max(0))
    }

    /// Everything that is visible and has a place in this map.
    fn visible<T>(&self, map: &[&str], mut with: impl FnMut(&Part, Place) -> T) -> Vec<T> {
        let parts = self.imp().parts.borrow();
        let shown = parts.iter().filter(|part| part.widget.is_visible());
        shown.filter_map(|part| Some(with(part, self.place(map, part.letter)?))).collect()
    }

    /// The rectangle of a letter, which for the chosen one can be that of the `*`.
    fn place(&self, map: &[&str], letter: char) -> Option<Place> {
        let is_chosen = self.imp().chosen.get() == Some(letter);
        place(map, letter).or_else(|| place(map, '*').filter(|_| is_chosen))
    }

    fn least_width(&self) -> i32 {
        let map = self.map(0);
        let count = count(map);
        let gap = self.gap();
        let widths = self.visible(map, |part, (columns, _)| {
            let (least, ..) = part.widget.measure(Orientation::Horizontal, -1);
            // What the whole grid needs so that this part gets enough.
            (least + gap) * count as i32 / columns.len() as i32 - gap
        });
        widths.into_iter().max().unwrap_or(0)
    }

    /// The height at which every part gets enough, if the rows have fixed shares of it.
    fn least_height(&self, width: i32, shares: &[f64]) -> i32 {
        let map = self.map(width);
        let (count, gap) = (count(map), self.gap());
        let all: f64 = shares.iter().sum();
        let fixed: i32 = self.fixed(width, shares).iter().sum();
        let heights = self.visible(map, |part, (columns, rows)| {
            let (_, wide) = self.side(&columns, count, width);
            let (least, ..) = part.widget.measure(Orientation::Vertical, wide);
            let own: f64 = shares[rows].iter().sum();
            if own > 0.0 { (f64::from(least + gap) * all / own).ceil() as i32 } else { 0 }
        });
        heights.into_iter().max().unwrap_or(0) + fixed - gap
    }

    /// How tall the rows without a share are, each with the gap below it. They take what they need and no more.
    fn fixed(&self, width: i32, shares: &[f64]) -> Vec<i32> {
        let map = self.map(width);
        let mut fixed = vec![0; shares.len()];
        self.visible(map, |part, (_, rows)| {
            if rows.len() == 1 && shares[rows.start] == 0.0 {
                let (least, ..) = part.widget.measure(Orientation::Vertical, width);
                fixed[rows.start] = fixed[rows.start].max(least + self.gap());
            }
        });
        fixed
    }

    /// The least and the wanted height of every row, and whether it takes the room that is left.
    fn rows(&self, map: &[&str], width: i32) -> (Vec<(i32, i32)>, Vec<bool>) {
        let count = count(map);
        let gap = self.gap();
        let mut rows = vec![(0, 0); map.len()];
        let mut grows = vec![false; map.len()];
        let mut tall = self.visible(map, |part, (columns, rows)| {
            let (_, wide) = self.side(&columns, count, width);
            let (least, wanted, ..) = part.widget.measure(Orientation::Vertical, wide);
            if takes_rest(map, part.letter) {
                return (rows, least, least, true);
            }
            (rows, least, wanted, part.widget.compute_expand(Orientation::Vertical))
        });
        // Parts with one row say how tall it is. Those with several only add what is still missing.
        tall.sort_by_key(|(rows, ..)| rows.len());
        for (range, least, wanted, is_growing) in tall {
            if is_growing && !grows[range.clone()].contains(&true) {
                grows[range.clone()].fill(true);
            }
            let inside = gap * (range.len() as i32 - 1);
            let have = rows[range.clone()].iter().fold((0, 0), |sum, row| (sum.0 + row.0, sum.1 + row.1));
            let missing = ((least - inside - have.0).max(0), (wanted - inside - have.1).max(0));
            let growing: Vec<usize> = range.clone().filter(|row| grows[*row]).collect();
            let taking: Vec<usize> = if growing.is_empty() {
                // The largest ones have a use for it, and a bar stays a bar.
                let largest = rows[range.clone()].iter().map(|row| row.1).max();
                range.filter(|row| Some(rows[*row].1) == largest).collect()
            } else {
                growing
            };
            for (at, row) in taking.iter().enumerate() {
                let row = &mut rows[*row];
                row.0 += share(missing.0, at, taking.len());
                row.1 = (row.1 + share(missing.1, at, taking.len())).max(row.0);
            }
        }
        (rows, grows)
    }

    fn arrange(&self, width: i32, height: i32) {
        let map = self.map_in(width, height);
        let (count, gap) = (count(map), self.gap());
        // Where every row begins, and where one after the last would.
        let edges = shares(map).map_or_else(
            || {
                let (rows, grows) = self.rows(map, width);
                let mut edges = vec![0];
                for tall in spread(&rows, &grows, height - self.gaps(&rows)) {
                    let last = edges[edges.len() - 1];
                    edges.push(last + if tall > 0 { tall + gap } else { 0 });
                }
                edges
            },
            |shares| divide(&shares, &self.fixed(width, &shares), height + gap),
        );
        let far = f64::from(pxf(48.0));
        // A map can leave something out.
        let own = self.imp();
        for part in &*own.parts.borrow() {
            let has_place = self.place(map, part.letter).is_some();
            part.widget.set_child_visible(has_place);
            if !has_place {
                part.now.set(None);
            }
        }
        self.visible(map, |part, (columns, rows)| {
            let (x, wide) = self.side(&columns, count, width);
            let y = edges[rows.start];
            let tall = (edges[rows.end] - gap - y).max(0);
            let goal = [x, y, wide, tall].map(f64::from);
            let field = match part.before.get().filter(|_| own.moves.get()) {
                Some(before) => between(before, goal, own.moved.at()),
                None => goal,
            };
            part.now.set(Some(field));
            let [x, y, wide, tall] = field;
            let (wide, tall) = (wide.round() as i32, tall.round() as i32);
            // GTK complains about parts that are given less than they need.
            let (least_wide, ..) = part.widget.measure(Orientation::Horizontal, -1);
            let wide = wide.max(least_wide);
            let (least_tall, ..) = part.widget.measure(Orientation::Vertical, wide);
            let below = motion::whole(self, far * (1.0 - part.arrived.at()));
            let (x, y) = (motion::whole(self, x), motion::whole(self, y));
            let place = graphene::Point::new(x as f32, (y + below) as f32);
            part.widget.allocate(
                wide,
                tall.max(least_tall),
                -1,
                Some(gsk::Transform::new().translate(&place)),
            );
        });
    }
}

/// How many columns a map has.
fn count(map: &[&str]) -> usize {
    map.first().map_or(1, |row| row.split(' ').next().map_or(1, str::len))
}

/// The numbers behind the rows, if there are any.
fn shares(map: &[&str]) -> Option<Vec<f64>> {
    map.iter().map(|row| row.split_once(' ')?.1.parse().ok()).collect()
}

/// Where every row begins if the height is divided as the numbers say, after some have taken what they need. Every row
/// has the gap below it.
fn divide(shares: &[f64], fixed: &[i32], height: i32) -> Vec<i32> {
    let all = shares.iter().sum::<f64>().max(f64::MIN_POSITIVE);
    let rest = f64::from(height - fixed.iter().sum::<i32>());
    let (mut sum, mut taken) = (0.0, 0);
    let ends = shares.iter().zip(fixed).map(|(share, fixed)| {
        sum += share;
        taken += fixed;
        (rest * sum / all).round() as i32 + taken
    });
    std::iter::once(0).chain(ends).collect()
}

fn between(before: Field, goal: Field, part: f64) -> Field {
    std::array::from_fn(|at| before[at] + (goal[at] - before[at]) * part)
}

/// Whether a letter is a capital one here, or has no place but that of the `*`.
fn takes_rest(map: &[&str], letter: char) -> bool {
    let capital = letter.to_ascii_uppercase();
    capital != letter && map.iter().any(|row| row.contains(capital)) || place(map, letter).is_none()
}

/// The rectangle of a letter, small or capital.
pub fn place(map: &[&str], letter: char) -> Option<Place> {
    let is_it = |other: char| other.eq_ignore_ascii_case(&letter);
    let range = |found: &mut dyn Iterator<Item = usize>| {
        found.fold(None, |range: Option<Range<usize>>, at| {
            Some(range.map_or(at..at + 1, |range| range.start.min(at)..range.end.max(at + 1)))
        })
    };
    let rows = range(&mut (0..map.len()).filter(|row| map[*row].contains(is_it)))?;
    let columns = range(&mut map[rows.start].match_indices(is_it).map(|(at, _)| at))?;
    Some((columns, rows))
}

/// One of `count` equal parts of a whole number, so that all of them add up again.
fn share(whole: i32, at: usize, count: usize) -> i32 {
    let (at, count) = (at as i32, count as i32);
    whole * (at + 1) / count - whole * at / count
}

/// Gives every row what it needs, then what it wants, and the rest to those that grow, or to all where none does.
fn spread(rows: &[(i32, i32)], grows: &[bool], height: i32) -> Vec<i32> {
    let sum = |of: &dyn Fn(usize) -> i32| f64::from((0..rows.len()).map(of).sum::<i32>());
    let least = sum(&|row| rows[row].0);
    let wanted = sum(&|row| rows[row].1);
    let spare = (f64::from(height) - least).max(0.0);
    let rest = (spare - (wanted - least)).max(0.0);
    let is_even = !grows.contains(&true);
    let grown = |row: usize| if grows[row] || is_even { rows[row].1 } else { 0 };
    let growing = sum(&grown).max(1.0);
    let (mut given, mut end) = (0, 0.0);
    let height_of = |(at, &(low, high)): (usize, &(i32, i32))| {
        let wish = f64::from(high - low) * (spare / (wanted - least).max(1.0)).min(1.0);
        // Rounded as a sum, so that the last row ends where the page does.
        end += f64::from(low) + wish + rest * f64::from(grown(at)) / growing;
        let row = f64::round(end) as i32 - given;
        given += row;
        row
    };
    rows.iter().enumerate().map(height_of).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_say_where_things_are() {
        let map = ["aaab", "aaab", "ccdd"];
        assert_eq!(place(&map, 'a'), Some((0..3, 0..2)));
        assert_eq!(place(&map, 'b'), Some((3..4, 0..2)));
        assert_eq!(place(&map, 'd'), Some((2..4, 2..3)));
        assert_eq!(place(&map, 'x'), None);
    }

    #[test]
    fn capital_letters_take_the_rest() {
        let map = ["SSPP", "ccPP"];
        assert_eq!(place(&map, 's'), Some((0..2, 0..1)));
        assert_eq!(place(&map, 'p'), Some((2..4, 0..2)));
        assert_eq!(['s', 'c', 'p'].map(|letter| takes_rest(&map, letter)), [true, false, true]);
        // Whatever is seen at the star has it for itself.
        let map = ["=", "*"];
        assert_eq!(['=', 's'].map(|letter| takes_rest(&map, letter)), [false, true]);
    }

    #[test]
    fn numbers_divide_the_height() {
        let map = ["aab 340", "ccb 110", "ccd 50"];
        assert_eq!((count(&map), count(&["aab"])), (3, 3));
        assert_eq!(shares(&map), Some(vec![340.0, 110.0, 50.0]));
        assert_eq!(shares(&["aab", "ccb"]), None);
        assert_eq!(place(&map, 'c'), Some((0..2, 1..3)));
        assert_eq!(divide(&[340.0, 110.0, 50.0], &[0; 3], 1000), [0, 680, 900, 1000]);
        assert_eq!(divide(&[1.0; 3], &[0; 3], 100), [0, 33, 67, 100]);
        assert_eq!(divide(&[30.0, 0.0, 10.0], &[0, 40, 0], 200), [0, 120, 160, 200]);
    }

    #[test]
    fn a_part_goes_from_one_place_to_another() {
        let (before, goal) = ([0.0, 0.0, 100.0, 50.0], [20.0, 10.0, 300.0, 50.0]);
        assert_eq!(between(before, goal, 0.0), before);
        assert_eq!(between(before, goal, 0.5), [10.0, 5.0, 200.0, 50.0]);
        assert_eq!(between(before, goal, 1.0), goal);
    }

    #[test]
    fn rows_fill_the_height() {
        let rows = [(100, 200), (0, 0), (50, 50)];
        let all = [true; 3];
        assert_eq!(spread(&rows, &all, 150), [100, 0, 50]);
        assert_eq!(spread(&rows, &all, 200), [150, 0, 50]);
        // More than anybody wanted goes to those that grow, and empty rows stay empty.
        assert_eq!(spread(&rows, &all, 500), [400, 0, 100]);
        assert_eq!(spread(&rows, &[false, false, true], 500), [200, 0, 300]);
        assert_eq!(spread(&rows, &[false; 3], 500), [400, 0, 100]);
        assert_eq!((0..3).map(|at| share(10, at, 3)).sum::<i32>(), 10);
    }
}
