//! The picture of a job: a snowflake in which every hexagon is a package. It grows from the middle while packages arrive,
//! and melts from the outside while they are deleted.

use std::{
    cell::{Cell, RefCell},
    f64::consts::TAU,
};

use gtk::{gdk, glib, gsk, prelude::*, subclass::prelude::*};

use super::{look, widgets::px};
use crate::engine::live::{Item, ItemKind, ItemState};

/// Even a small job gets a snowflake that looks like one. Each package takes several hexagons then.
const LEAST_CELLS: usize = 420;
/// Where branches leave an arm, and how long they are, both as parts of the arm.
const BRANCHES: [(f64, f64); 4] = [(0.40, 0.30), (0.56, 0.27), (0.72, 0.19), (0.87, 0.09)];
/// How long a hexagon takes to appear, in seconds.
const APPEARS: f64 = 0.45;
/// Pictures per second are enough for the slow movements here.
const PAUSE: f64 = 1.0 / 40.0;

/// What there is to see.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Mode {
    /// Nobody knows yet how much there is to do. Light runs over an empty snowflake.
    #[default]
    Looking,
    Growing,
    /// Goes away, down to the part that is left.
    Melting(f64),
    /// Everything is there, and light runs over it.
    Shining,
    /// Everything is there and rests.
    Done,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Fill {
    #[default]
    Empty,
    Download,
    Build,
    Failed,
    /// Being worked on, with how much of it is done.
    Active(f32, bool),
}

#[derive(Clone, Copy, Debug, Default)]
struct Hexagon {
    x: f64,
    y: f64,
    fill: Fill,
    since: f64,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Crystal {
        pub(super) cells: RefCell<Vec<Hexagon>>,
        /// How far the snowflake reaches from its middle, in hexagons.
        pub(super) reach: Cell<f64>,
        pub(super) mode: Cell<Mode>,
        pub(super) names: RefCell<Vec<String>>,
        /// Which package each hexagon belongs to, in the order in which they began.
        pub(super) owners: RefCell<Vec<usize>>,
        pub(super) time: Cell<f64>,
        pub(super) drawn: Cell<f64>,
        /// Until when something still moves.
        pub(super) moves_until: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Crystal {
        const NAME: &'static str = "NixManagerCrystal";
        type Type = super::Crystal;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("crystal");
            class.set_accessible_role(gtk::AccessibleRole::Img);
        }
    }

    impl ObjectImpl for Crystal {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().set_up();
        }
    }

    impl WidgetImpl for Crystal {
        fn measure(&self, orientation: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            let wanted = if orientation == gtk::Orientation::Horizontal { 300.0 } else { 280.0 };
            (px(180.0), px(wanted), -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().draw(snapshot);
        }
    }
}

glib::wrapper! {
    pub struct Crystal(ObjectSubclass<imp::Crystal>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Crystal {
    pub fn new() -> Self {
        glib::Object::new()
    }

    fn set_up(&self) {
        self.set_has_tooltip(true);
        self.connect_query_tooltip(|crystal, x, y, _, tooltip| {
            match crystal.name_at(f64::from(x), f64::from(y)) {
                Some(name) => {
                    tooltip.set_text(Some(&name));
                    true
                }
                None => false,
            }
        });
        self.add_tick_callback(|crystal, clock| {
            let own = crystal.imp();
            let now = clock.frame_time() as f64 / 1e6;
            own.time.set(now);
            let is_alive = look().animations
                && (now < own.moves_until.get()
                    || matches!(own.mode.get(), Mode::Looking | Mode::Shining | Mode::Melting(_))
                    || own.cells.borrow().iter().any(|cell| matches!(cell.fill, Fill::Active(..))));
            if is_alive && now - own.drawn.get() >= PAUSE {
                own.drawn.set(now);
                crystal.queue_draw();
            }
            glib::ControlFlow::Continue
        });
        self.grow_to(LEAST_CELLS);
    }

    fn grow_to(&self, count: usize) {
        let own = self.imp();
        if own.cells.borrow().len() >= count && own.cells.borrow().len() < count * 2 {
            return;
        }
        let cells = snowflake(count);
        own.reach.set(cells.iter().map(|(x, y)| x.hypot(*y)).fold(1.0, f64::max) + 0.6);
        own.cells.replace(cells.into_iter().map(|(x, y)| Hexagon { x, y, ..Hexagon::default() }).collect());
    }

    pub fn set_mode(&self, mode: Mode) {
        let own = self.imp();
        if own.mode.replace(mode) != mode {
            if matches!(mode, Mode::Done | Mode::Shining) {
                own.moves_until.set(self.now() + APPEARS);
            }
            self.queue_draw();
        }
    }

    fn now(&self) -> f64 {
        glib::monotonic_time() as f64 / 1e6
    }

    /// Brings the picture in line with the packages.
    pub fn show(&self, items: &[Item]) {
        let own = self.imp();
        self.grow_to(items.len().max(LEAST_CELLS));
        // Packages take their place when they begin, so the snowflake grows from the inside.
        let mut order: Vec<usize> =
            (0..items.len()).filter(|index| items[*index].state != ItemState::Waiting).collect();
        order.sort_by_key(|index| (items[*index].since.or(items[*index].ended), *index));
        let mut cells = own.cells.borrow_mut();
        let now = self.now();
        let share = cells.len() as f64 / items.len().max(1) as f64;
        let place = |at: usize| (at as f64 * share).round() as usize;
        let mut has_changed = false;
        for (at, index) in order.iter().enumerate() {
            let item = &items[*index];
            let is_build = item.kind == ItemKind::Build;
            let (start, end) = (place(at), place(at + 1).min(cells.len()));
            let done = start + ((end - start) as f64 * item.fraction()) as usize;
            for (number, cell) in cells[start..end].iter_mut().enumerate() {
                let fill = match item.state {
                    ItemState::Failed => Fill::Failed,
                    ItemState::Active if start + number >= done => {
                        Fill::Active(item.fraction() as f32, is_build)
                    }
                    _ if is_build => Fill::Build,
                    _ => Fill::Download,
                };
                if cell.fill != fill {
                    let was_active = matches!(cell.fill, Fill::Active(..));
                    let is_active = matches!(fill, Fill::Active(..));
                    if !(was_active && is_active) {
                        // A few of them at once come one after another, like something that freezes.
                        cell.since = now + (number as f64 * 0.012).min(0.3);
                    }
                    cell.fill = fill;
                    has_changed = true;
                }
            }
        }
        if has_changed {
            own.moves_until.set(now + APPEARS + 0.3);
            drop(cells);
            self.queue_draw();
            let words = |index: &usize| {
                let item = &items[*index];
                format!("{} {}", item.name, item.version).trim().to_string()
            };
            own.names.replace(order.iter().map(words).collect());
            own.owners.replace((0..=order.len()).map(place).collect());
        }
    }

    /// Size of one step of the grid, and the middle of the picture.
    fn grid(&self) -> (f64, f64, f64) {
        let (width, height) = (f64::from(self.width()), f64::from(self.height()));
        (width.min(height) / 2.0 / self.imp().reach.get(), width / 2.0, height / 2.0)
    }

    fn name_at(&self, x: f64, y: f64) -> Option<String> {
        let own = self.imp();
        let (step, middle_x, middle_y) = self.grid();
        let (x, y) = ((x - middle_x) / step, (y - middle_y) / step);
        let cell = own.cells.borrow().iter().position(|cell| (cell.x - x).hypot(cell.y - y) < 0.55)?;
        let owner = own.owners.borrow().windows(2).position(|range| (range[0]..range[1]).contains(&cell))?;
        own.names.borrow().get(owner).cloned()
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let own = self.imp();
        let look = look();
        let (step, middle_x, middle_y) = self.grid();
        let now = if look.animations { self.now() } else { f64::MAX };
        let cells = own.cells.borrow();
        let reach = own.reach.get();
        let mode = own.mode.get();
        let empty = look.palette.surface_container.mix(look.palette.outline, 0.45);
        let mut groups: Vec<(gdk::RGBA, gsk::PathBuilder)> = Vec::new();
        let mut add = |color: gdk::RGBA, x: f64, y: f64, size: f64| {
            let at = groups.iter().position(|(other, _)| *other == color).unwrap_or_else(|| {
                groups.push((color, gsk::PathBuilder::new()));
                groups.len() - 1
            });
            hexagon(&groups[at].1, middle_x + x * step, middle_y + y * step, size * step);
        };
        // A thin gap looks good between large hexagons, but would swallow small ones.
        let full = if step > 9.0 { 0.52 } else { 0.5 };
        // Colors in a few steps only, so that thousands of hexagons stay a handful of shapes.
        let coarse = |value: f64| (value * 8.0).round() / 8.0;
        let left = if let Mode::Melting(gone) = mode { cells.len() as f64 * (1.0 - gone) } else { f64::MAX };
        for (index, cell) in cells.iter().enumerate() {
            let distance = cell.x.hypot(cell.y) / reach;
            let light = if look.animations && matches!(mode, Mode::Looking | Mode::Shining) {
                // A ring of light that runs outwards.
                let ring = (now * 0.55).rem_euclid(1.5);
                (1.0 - ((distance - ring) / 0.22).abs()).max(0.0)
            } else {
                0.0
            };
            let fill = match mode {
                Mode::Looking => Fill::Empty,
                Mode::Shining | Mode::Done if cell.fill == Fill::Empty => Fill::Download,
                Mode::Melting(_) => Fill::Download,
                _ => cell.fill,
            };
            let solid = match fill {
                Fill::Empty => {
                    let color = empty.mix(look.palette.primary, (coarse(light) * 0.55) as f32);
                    add(color.rgba(1.0), cell.x, cell.y, full * 0.86);
                    continue;
                }
                Fill::Active(done, is_build) => {
                    add(empty.rgba(1.0), cell.x, cell.y, full * 0.86);
                    let beat = if look.animations {
                        0.5 + 0.5 * (now * 3.2 + index as f64 * 0.7).sin()
                    } else {
                        1.0
                    };
                    let color = if is_build { look.palette.tertiary } else { look.palette.primary };
                    let size = full * (0.35 + 0.5 * f64::from(done)).min(0.85);
                    add(color.rgba((0.45 + 0.55 * coarse(beat)) as f32), cell.x, cell.y, size);
                    continue;
                }
                Fill::Download => look.palette.primary,
                Fill::Build => look.palette.tertiary,
                Fill::Failed => look.palette.error,
            };
            let mut size = full;
            let mut color = solid;
            if mode == Mode::Growing || mode == Mode::Done {
                let part = ((now - cell.since) / APPEARS).clamp(0.0, 1.0);
                if part < 1.0 {
                    add(empty.rgba(1.0), cell.x, cell.y, full * 0.86);
                    size *= swing(part);
                    color = look.palette.on_surface.mix(solid, coarse(part) as f32);
                }
            }
            if let Mode::Melting(_) = mode {
                // The outermost ones shrink before they go.
                let rest = ((left - index as f64) / (cells.len() as f64 * 0.04)).clamp(0.0, 1.0);
                add(empty.rgba(1.0), cell.x, cell.y, full * 0.86);
                if rest <= 0.0 {
                    continue;
                }
                size *= rest;
            }
            let color = color.mix(look.palette.on_surface, (coarse(light) * 0.5) as f32);
            add(color.rgba(1.0), cell.x, cell.y, size);
        }
        for (color, path) in groups {
            snapshot.append_fill(&path.to_path(), gsk::FillRule::Winding, &color);
        }
    }
}

/// Goes a little over the goal and comes back.
fn swing(part: f64) -> f64 {
    let back = 1.9;
    let rest = part - 1.0;
    1.0 + (back + 1.0) * rest.powi(3) + back * rest.powi(2)
}

fn hexagon(path: &gsk::PathBuilder, x: f64, y: f64, size: f64) {
    for corner in 0..6 {
        let (sine, cosine) = (f64::from(corner) * TAU / 6.0).sin_cos();
        // From the middle to a corner it is farther than to a side.
        let (x, y) = ((x + sine * size * 1.12) as f32, (y + cosine * size * 1.12) as f32);
        if corner == 0 { path.move_to(x, y) } else { path.line_to(x, y) }
    }
    path.close();
}

/// The middles of the hexagons, from the inside to the outside. All six arms and both of their sides are the same.
fn snowflake(count: usize) -> Vec<(f64, f64)> {
    let mut length = 1.0;
    loop {
        let cells = shape(length);
        if cells.len() >= count {
            return cells;
        }
        length += 0.5;
    }
}

fn shape(length: f64) -> Vec<(f64, f64)> {
    // One half of an arm. `along` goes to its tip, and `aside` in the direction of the next arm.
    let is_part = |along: f64, aside: f64| {
        let (x, y) = (along + aside / 2.0, aside * 0.75_f64.sqrt());
        along + aside <= (0.25 * length).max(1.0)
            || (y <= (0.032 * length).max(0.1) && x <= length)
            || BRANCHES.iter().any(|(place, reach)| {
                (along - place * length).abs() <= (0.024 * length).max(0.5) && aside <= reach * length
            })
    };
    let mut half = Vec::new();
    for along in 0..=length as i32 + 1 {
        for aside in 0..=along {
            let (a, b) = (f64::from(along), f64::from(aside));
            if is_part(a, b) {
                half.push((a + b / 2.0 + b * 0.95, along, aside));
            }
        }
    }
    half.sort_by(|left, right| left.0.total_cmp(&right.0));
    const ARMS: [(i32, i32); 6] = [(1, 0), (0, 1), (-1, 1), (-1, 0), (0, -1), (1, -1)];
    let mut seen = std::collections::HashSet::new();
    let mut cells = Vec::new();
    for (_, along, aside) in half {
        for arm in 0..6 {
            let (one, next) = (ARMS[arm], ARMS[(arm + 1) % 6]);
            for (first, second) in [(along, aside), (aside, along)] {
                let place = (first * one.0 + second * next.0, first * one.1 + second * next.1);
                if seen.insert(place) {
                    let (q, r) = (f64::from(place.0), f64::from(place.1));
                    // Turned by a quarter, so that one arm points up.
                    cells.push((r * 0.75_f64.sqrt(), q + r / 2.0));
                }
            }
        }
    }
    cells
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_room_for_every_package() {
        for count in [1, 7, 420, 2700] {
            let cells = snowflake(count);
            assert!(cells.len() >= count, "{count}");
            assert_eq!(cells[0], (0.0, 0.0));
            // It is the same on both sides.
            let sum: f64 = cells.iter().map(|(x, _)| x).sum();
            assert!(sum.abs() < 1e-6);
        }
        assert!((swing(1.0) - 1.0).abs() < 1e-9);
    }
}
