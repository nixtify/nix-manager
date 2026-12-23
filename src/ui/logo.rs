//! The picture of a job: the logo of NixOS, put together from small triangles. Every package brings some of them. It
//! grows from the middle while packages arrive, and melts from the outside while they are deleted.

use std::{
    cell::{Cell, RefCell},
    f64::consts::TAU,
};

use gtk::{gdk, glib, graphene, prelude::*, subclass::prelude::*};

use super::{look, widgets::px};
use crate::{
    engine::live::{Item, ItemKind, ItemState},
    theme::Color,
};

/// One lambda of the logo on a grid of triangles, seen from the middle of the logo: half a side of a triangle to the
/// right, and the height of one down. The corners of the real logo are on this grid, so its edges stay straight.
const LAMBDA: [(i32, i32); 9] =
    [(-21, 1), (5, 27), (-7, 27), (-14, 20), (-21, 27), (-27, 27), (-30, 24), (-20, 14), (-27, 7)];
/// How far the logo reaches to the side and down, in heights of a triangle.
const REACH: (f64, f64) = (31.2, 27.0);
/// This many neighbours in one lambda come before the next lambda has its turn.
const NEIGHBOURS: usize = 6;
/// How far every other lambda steps back where both have the same color.
const SHADE: f32 = 0.3;
/// How long a triangle takes to appear, in seconds.
const APPEARS: f64 = 0.45;
/// Pictures per second are enough for the slow movements here.
const PAUSE: f64 = 1.0 / 40.0;

/// What there is to see.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Mode {
    /// Nobody knows yet how much there is to do. Light runs over an empty logo.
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
struct Triangle {
    /// Its middle, in heights of a triangle of the grid.
    x: f64,
    y: f64,
    /// From the middle to a corner.
    size: f64,
    points_down: bool,
    /// Every other lambda has another color, as in the real logo.
    is_second: bool,
    fill: Fill,
    since: f64,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Logo {
        pub(super) cells: RefCell<Vec<Triangle>>,
        pub(super) mode: Cell<Mode>,
        pub(super) names: RefCell<Vec<String>>,
        /// Which package each triangle belongs to, in the order in which they began.
        pub(super) owners: RefCell<Vec<usize>>,
        pub(super) time: Cell<f64>,
        pub(super) drawn: Cell<f64>,
        /// Until when something still moves.
        pub(super) moves_until: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Logo {
        const NAME: &'static str = "NixManagerLogo";
        type Type = super::Logo;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("logo");
            class.set_accessible_role(gtk::AccessibleRole::Img);
        }
    }

    impl ObjectImpl for Logo {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().set_up();
        }
    }

    impl WidgetImpl for Logo {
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
    pub struct Logo(ObjectSubclass<imp::Logo>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Logo {
    pub fn new() -> Self {
        glib::Object::new()
    }

    fn set_up(&self) {
        self.set_has_tooltip(true);
        self.connect_query_tooltip(|logo, x, y, _, tooltip| match logo.name_at(f64::from(x), f64::from(y)) {
            Some(name) => {
                tooltip.set_text(Some(&name));
                true
            }
            None => false,
        });
        self.add_tick_callback(|logo, clock| {
            let own = logo.imp();
            let now = clock.frame_time() as f64 / 1e6;
            own.time.set(now);
            let is_alive = look().animations
                && (now < own.moves_until.get()
                    || matches!(own.mode.get(), Mode::Looking | Mode::Shining | Mode::Melting(_))
                    || own.cells.borrow().iter().any(|cell| matches!(cell.fill, Fill::Active(..))));
            if is_alive && now - own.drawn.get() >= PAUSE {
                own.drawn.set(now);
                logo.queue_draw();
            }
            glib::ControlFlow::Continue
        });
        self.make_room(1);
    }

    /// Large jobs get smaller triangles.
    fn make_room(&self, count: usize) {
        let own = self.imp();
        let mut parts = 1;
        while triangles_in(parts) < count {
            parts += 1;
        }
        if own.cells.borrow().len() != triangles_in(parts) {
            own.cells.replace(triangles(parts));
        }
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
        self.make_room(items.len());
        // Packages take their place when they begin, so the logo grows from the inside.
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
                        // A few of them at once come one after another.
                        cell.since = now + (number as f64 * 0.004).min(0.3);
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
        ((width / 2.0 / REACH.0).min(height / 2.0 / REACH.1), width / 2.0, height / 2.0)
    }

    fn name_at(&self, x: f64, y: f64) -> Option<String> {
        let own = self.imp();
        let (step, middle_x, middle_y) = self.grid();
        let (x, y) = ((x - middle_x) / step, (y - middle_y) / step);
        let cell = own.cells.borrow().iter().position(|cell| (cell.x - x).hypot(cell.y - y) < cell.size)?;
        let owner = own.owners.borrow().windows(2).position(|range| (range[0]..range[1]).contains(&cell))?;
        own.names.borrow().get(owner).cloned()
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let own = self.imp();
        let look = look();
        let palette = &look.palette;
        let (step, middle_x, middle_y) = self.grid();
        let now = if look.animations { self.now() } else { f64::MAX };
        let cells = own.cells.borrow();
        let mode = own.mode.get();
        let empty = palette.surface_container.mix(palette.outline, 0.45);
        // One picture for all colors costs much less than a shape of its own for each.
        let size = graphene::Rect::new(0.0, 0.0, self.width() as f32, self.height() as f32);
        let picture = snapshot.append_cairo(&size);
        let place = |x: f64, y: f64| (middle_x + x * step, middle_y + y * step);
        // The whole logo lies below, for everything that is still missing.
        for second in [false, true] {
            outline(&picture, second, place);
            picture.set_source_color(
                &if second { empty.mix(palette.surface_container, SHADE) } else { empty }.rgba(1.0),
            );
            let _ = picture.fill();
        }
        let mut groups: Vec<(gdk::RGBA, Vec<Corners>)> = Vec::new();
        let mut add = |color: gdk::RGBA, cell: &Triangle, part: f64| {
            let at = groups.iter().position(|(other, _)| *other == color).unwrap_or_else(|| {
                groups.push((color, Vec::new()));
                groups.len() - 1
            });
            groups[at].1.push(cell.corners(part));
        };
        // Colors in a few steps only, so that thousands of triangles stay a handful of shapes.
        let coarse = |value: f64| (value * 8.0).round() / 8.0;
        let left = if let Mode::Melting(gone) = mode { cells.len() as f64 * (1.0 - gone) } else { f64::MAX };
        for (index, cell) in cells.iter().enumerate() {
            let tone = |color: Color| if cell.is_second { color.mix(palette.surface, SHADE) } else { color };
            let main = if cell.is_second { palette.secondary } else { palette.primary };
            let light = if look.animations && matches!(mode, Mode::Looking | Mode::Shining) {
                // A ring of light that runs outwards.
                let ring = (now * 0.55).rem_euclid(1.5);
                (1.0 - ((cell.x.hypot(cell.y) / REACH.0 - ring) / 0.22).abs()).max(0.0)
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
                    if coarse(light) > 0.0 {
                        let color = tone(empty).mix(main, (coarse(light) * 0.55) as f32);
                        add(color.rgba(1.0), cell, 1.0);
                    }
                    continue;
                }
                Fill::Active(done, is_build) => {
                    let beat = if look.animations {
                        0.5 + 0.5 * (now * 3.2 + index as f64 * 0.7).sin()
                    } else {
                        1.0
                    };
                    let color = if is_build { tone(palette.tertiary) } else { main };
                    let part = (0.35 + 0.5 * f64::from(done)).min(0.85);
                    add(color.rgba((0.45 + 0.55 * coarse(beat)) as f32), cell, part);
                    continue;
                }
                Fill::Download => main,
                Fill::Build => tone(palette.tertiary),
                Fill::Failed => palette.error,
            };
            let mut part = 1.0;
            let mut color = solid;
            if mode == Mode::Growing || mode == Mode::Done {
                let age = ((now - cell.since) / APPEARS).clamp(0.0, 1.0);
                if age < 1.0 {
                    part = swing(age);
                    color = palette.on_surface.mix(solid, coarse(age) as f32);
                }
            }
            if let Mode::Melting(_) = mode {
                // The outermost ones shrink before they go.
                part = ((left - index as f64) / (cells.len() as f64 * 0.04)).clamp(0.0, 1.0);
                if part <= 0.0 {
                    continue;
                }
            }
            let color = color.mix(palette.on_surface, (coarse(light) * 0.5) as f32);
            add(color.rgba(1.0), cell, part);
        }
        for (color, triangles) in groups {
            for corners in triangles {
                polygon(&picture, corners.into_iter(), place);
            }
            picture.set_source_color(&color);
            let _ = picture.fill();
        }
    }
}

/// Goes a little over the goal and comes back.
fn swing(part: f64) -> f64 {
    let back = 1.9;
    let rest = part - 1.0;
    1.0 + (back + 1.0) * rest.powi(3) + back * rest.powi(2)
}

type Corners = [(f64, f64); 3];

impl Triangle {
    fn corners(&self, part: f64) -> Corners {
        let size = self.size * part;
        let (side, tip) = (size * 0.75_f64.sqrt(), if self.points_down { size } else { -size });
        let base = self.y - tip / 2.0;
        [(self.x, self.y + tip), (self.x + side, base), (self.x - side, base)]
    }
}

fn polygon(
    picture: &gtk::cairo::Context,
    corners: impl Iterator<Item = (f64, f64)>,
    place: impl Fn(f64, f64) -> (f64, f64),
) {
    for (number, (x, y)) in corners.enumerate() {
        let (x, y) = place(x, y);
        if number == 0 { picture.move_to(x, y) } else { picture.line_to(x, y) }
    }
    picture.close_path();
}

/// Three of the six lambdas.
fn outline(picture: &gtk::cairo::Context, second: bool, place: impl Fn(f64, f64) -> (f64, f64)) {
    for arm in (0..6).filter(|arm| (arm % 2 == 1) == second) {
        let corners = LAMBDA.iter().map(|&(x, y)| turned(f64::from(x) / 3.0_f64.sqrt(), f64::from(y), arm));
        polygon(picture, corners, &place);
    }
}

/// Adds the logo as a small icon to a square with this side.
pub fn icon(picture: &gtk::cairo::Context, side: f64) {
    let step = side / 2.0 / REACH.0;
    for second in [false, true] {
        outline(picture, second, |x, y| (side / 2.0 + x * step, side / 2.0 + y * step));
    }
}

/// Turned by some sixths of a circle.
fn turned(x: f64, y: f64, sixths: u32) -> (f64, f64) {
    let (sine, cosine) = (f64::from(sixths) * TAU / 6.0).sin_cos();
    (x * cosine - y * sine, x * sine + y * cosine)
}

/// How many triangles there are when each one of the grid is split along its sides.
fn triangles_in(parts: usize) -> usize {
    6 * 387 * parts * parts
}

/// The pieces of the logo, from the inside to the outside.
fn triangles(parts: usize) -> Vec<Triangle> {
    let corners = LAMBDA.map(|(x, y)| (x * parts as i32, y * parts as i32));
    let is_inside = |x: f64, y: f64| {
        let next = corners.iter().cycle().skip(1);
        let crossings = corners.iter().zip(next).filter(|((ax, ay), (bx, by))| {
            let [ax, ay, bx, by] = [ax, ay, bx, by].map(|number| f64::from(*number));
            (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax
        });
        crossings.count() % 2 == 1
    };
    let mut lambda = Vec::new();
    for row in 0..27 * parts as i32 {
        for column in -30 * parts as i32..=5 * parts as i32 {
            // They point up and down in turns.
            let points_down = (row + column).rem_euclid(2) == 1;
            let (x, y) = (f64::from(column), f64::from(row) + if points_down { 1.0 } else { 2.0 } / 3.0);
            if is_inside(x, y) {
                lambda.push((x / 3.0_f64.sqrt() / parts as f64, y / parts as f64, points_down));
            }
        }
    }
    lambda.sort_by(|one, other| one.0.hypot(one.1).total_cmp(&other.0.hypot(other.1)));
    let mut all = Vec::new();
    for neighbours in lambda.chunks(NEIGHBOURS) {
        for arm in 0..6 {
            all.extend(neighbours.iter().map(|&(x, y, points_down)| {
                let ((x, y), is_second) = (turned(x, y, arm), arm % 2 == 1);
                let size = 2.0 / 3.0 / parts as f64;
                Triangle {
                    x,
                    y,
                    size,
                    points_down: points_down != is_second,
                    is_second,
                    ..Triangle::default()
                }
            }));
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangles_fill_the_logo() {
        for parts in [1, 2, 3] {
            let all = triangles(parts);
            assert_eq!(all.len(), triangles_in(parts));
            // It is the same all around.
            let (x, y) = all.iter().fold((0.0, 0.0), |sum, one| (sum.0 + one.x, sum.1 + one.y));
            assert!(x.abs() < 1e-6 && y.abs() < 1e-6);
            assert!(all.iter().all(|one| one.x.abs() < REACH.0 && one.y.abs() < REACH.1));
        }
        assert!((swing(1.0) - 1.0).abs() < 1e-9);
    }
}
