//! The logo of NixOS as something that lives: made of letters, pixels or triangles. In a job every package brings a part
//! of it, so that it grows from the middle while packages arrive, and goes from the outside while they are deleted.

use std::{
    cell::{Cell, RefCell},
    f64::consts::TAU,
    time::Duration,
};

use gtk::{gdk, glib, graphene, gsk, pango, prelude::*, subclass::prelude::*};

use super::{look, motion, widgets::px};
use crate::{
    config::Emblem,
    engine::live::{Item, ItemKind, ItemState},
    theme::{Color, Palette},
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
/// How long a piece takes to appear, in seconds.
const APPEARS: f64 = 0.45;
/// How long the whole logo takes to appear when it does so at once.
const ARRIVES: f64 = 0.9;
/// Pictures per second are enough for the slow movements here.
const PAUSE: f64 = 1.0 / 40.0;
/// At rest, one second in so many brings one letter to life, which then shows so many others until it is itself again.
const SELDOM: u32 = 5;
const OTHERS: u32 = 4;
/// The letters that Nix uses in the names of the store.
const LETTERS: &[u8; 32] = b"0123456789abcdfghijklmnpqrsvwxyz";
/// Size of a letter where there is room, and the smallest one for jobs with very many packages.
const LETTER: (f32, f64) = (9.5, 7.0);
/// Side of a pixel, in heights of a triangle.
const PIXEL: f64 = 1.5;
/// How far a drop of light is visible behind its head.
const TRAIL: f64 = 15.0;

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

/// One piece of the logo.
#[derive(Clone, Copy, Debug, Default)]
struct Piece {
    /// Its middle, in heights of a triangle of the grid.
    x: f64,
    y: f64,
    /// From the middle to a corner.
    size: f64,
    points_down: bool,
    /// Every other lambda has another color, as in the real logo.
    is_second: bool,
    /// How much of it lies inside the logo.
    cover: f32,
    /// Where it is among the letters.
    row: usize,
    column: usize,
    letter: u8,
    fill: Fill,
    since: f64,
}

/// What the pieces were made for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Grid {
    emblem: Emblem,
    /// How often a piece is split.
    parts: usize,
    /// Size of a letter, and the room that it takes, in pixels.
    letter: f64,
    advance: f64,
    height: f64,
    columns: usize,
    rows: usize,
}

/// The corners of something that is drawn.
type Shape = Vec<(f64, f64)>;

/// A letter with its color, or a gap.
type Letter = Option<(u8, gdk::RGBA)>;

/// One line of letters, and the picture of it. Most lines stay the same from one picture to the next.
#[derive(Default)]
struct Line {
    letters: Vec<Letter>,
    picture: Option<gsk::RenderNode>,
}

/// How a piece looks right now.
struct Look {
    color: gdk::RGBA,
    part: f64,
    /// Whether it still looks for its letter.
    is_restless: bool,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Logo {
        pub(super) pieces: RefCell<Vec<Piece>>,
        pub(super) grid: Cell<Option<Grid>>,
        /// What the pieces were asked for: style, width, height and number of packages.
        pub(super) wish: Cell<Option<(Emblem, i32, i32, usize)>>,
        /// Whether the pieces are new and know nothing yet.
        pub(super) is_fresh: Cell<bool>,
        /// Its own style, where it does not follow the settings.
        pub(super) emblem: Cell<Option<Emblem>>,
        /// How many packages have to fit.
        pub(super) count: Cell<usize>,
        pub(super) mode: Cell<Mode>,
        /// What the letters say, line by line.
        pub(super) text: RefCell<String>,
        /// The lines as they were drawn last.
        pub(super) lines: RefCell<Vec<Line>>,
        pub(super) names: RefCell<Vec<String>>,
        /// Which package each piece belongs to, in the order in which they began.
        pub(super) owners: RefCell<Vec<usize>>,
        pub(super) drawn: Cell<f64>,
        /// When the whole logo began to appear.
        pub(super) arrived: Cell<f64>,
        /// Until when something still moves.
        pub(super) moves_until: Cell<f64>,
        /// Whether the clock of the window runs for it.
        pub(super) is_moving: Cell<bool>,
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
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        /// It is drawn as large as its place. In the side panel there are 130 beside the facts.
        fn measure(&self, orientation: gtk::Orientation, width: i32) -> (i32, i32, i32, i32) {
            if self.emblem.get().is_some() {
                // A sample is as large as its place.
                return (1, 1, -1, -1);
            }
            let least = px(120.0);
            let wanted = match orientation {
                gtk::Orientation::Horizontal => px(300.0),
                _ if width < 0 => px(280.0),
                // More would stay empty.
                _ => px(280.0).min((f64::from(width) * REACH.1 / REACH.0).ceil() as i32).max(least),
            };
            (least, wanted, -1, -1)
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

    /// The finished logo in one style, whatever the settings say.
    pub fn sample(emblem: Emblem) -> Self {
        let logo = Self::new();
        logo.imp().emblem.set(Some(emblem));
        logo.set_mode(Mode::Done);
        logo.set_can_target(false);
        logo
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
    }

    fn is_alive(&self) -> bool {
        let own = self.imp();
        look().animations
            && self.is_mapped()
            && (self.now() < own.moves_until.get()
                || matches!(own.mode.get(), Mode::Looking | Mode::Shining | Mode::Melting(_))
                || own.pieces.borrow().iter().any(|piece| matches!(piece.fill, Fill::Active(..))))
    }

    /// Keeps drawing for as long as something moves. Every change is drawn once, and that asks for this again.
    fn keep_moving(&self) {
        if !self.is_alive() || self.imp().is_moving.replace(true) {
            return;
        }
        self.add_tick_callback(|logo, clock| {
            let own = logo.imp();
            if !logo.is_alive() {
                own.is_moving.set(false);
                logo.queue_draw();
                return glib::ControlFlow::Break;
            }
            let now = clock.frame_time() as f64 / 1e6;
            if now - own.drawn.get() >= PAUSE {
                own.drawn.set(now);
                logo.queue_draw();
            }
            glib::ControlFlow::Continue
        });
    }

    /// What the letters say. Without it they say nothing in particular.
    pub fn set_text(&self, text: &str) {
        let own = self.imp();
        if *own.text.borrow() != text {
            own.text.replace(text.into());
            own.grid.set(None);
            own.wish.set(None);
            self.queue_draw();
        }
    }

    /// Lets the whole logo appear, piece by piece.
    pub fn arrive(&self) {
        let own = self.imp();
        own.mode.set(Mode::Done);
        own.arrived.set(self.now());
        own.moves_until.set(self.now() + ARRIVES + APPEARS + 0.2);
        self.queue_draw();
    }

    /// Now and then, one letter of the logo at rest looks for its place again. The other styles stand still: a triangle or
    /// a pixel is so large that it would only blink.
    pub fn stay_awake(&self) {
        motion::repeat(self, Duration::from_secs(1), |logo| {
            let (own, now) = (logo.imp(), logo.now());
            let is_letters = own.grid.get().is_some_and(|grid| grid.emblem == Emblem::Letters);
            if !is_letters || own.mode.get() != Mode::Done || now < own.moves_until.get() {
                return;
            }
            let count = own.pieces.borrow().len();
            if let Some(at) = restless(now as usize, count).filter(|_| motion::may_play(logo)) {
                own.pieces.borrow_mut()[at].since = now;
                logo.settle(OTHERS);
            }
        });
    }

    /// Draws one letter that looks for its place. The clock of the window would ask for ten times as many pictures.
    fn settle(&self, left: u32) {
        self.queue_draw();
        if left > 0 {
            let logo = self.downgrade();
            glib::timeout_add_local_once(Duration::from_secs_f64(APPEARS / f64::from(OTHERS)), move || {
                logo.upgrade().inspect(|logo| logo.settle(left - 1));
            });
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

    /// Makes the pieces for the size, the style and the number of packages there are now.
    fn cut(&self) {
        let own = self.imp();
        let emblem = own.emblem.get().unwrap_or_else(|| look().emblem);
        let count = own.count.get();
        let wish = (emblem, self.width(), self.height(), count);
        if self.width() == 0 || self.height() == 0 || own.wish.replace(Some(wish)) == Some(wish) {
            return;
        }
        let mut grid = Grid { emblem, parts: 1, ..Grid::default() };
        grid.letter = f64::from(super::widgets::pxf(LETTER.0)).round().min(wish.2 as f64 / 24.0).max(3.0);
        loop {
            if emblem == Emblem::Letters {
                self.measure_letters(&mut grid);
            }
            let is_last = emblem == Emblem::Letters && grid.letter <= LETTER.1;
            let is_enough = |pieces: &[Piece]| pieces.len() >= count || is_last;
            if own.grid.get() == Some(grid) && is_enough(&own.pieces.borrow()) {
                return;
            }
            let pieces = match emblem {
                Emblem::Letters => self.letters(&grid),
                Emblem::Pixels => pixels(grid.parts),
                Emblem::Triangles | Emblem::Plain => triangles(grid.parts),
            };
            if is_enough(&pieces) {
                own.pieces.replace(pieces);
                own.grid.set(Some(grid));
                own.lines.take();
                own.is_fresh.set(true);
                return;
            }
            grid.parts += 1;
            grid.letter -= 1.0;
        }
    }

    fn measure_letters(&self, grid: &mut Grid) {
        let (step, ..) = self.scale();
        let layout = self.layout(grid.letter);
        layout.set_text("0000000000");
        grid.advance = f64::from(layout.size().0) / f64::from(pango::SCALE) / 10.0;
        grid.height = (grid.letter * 1.12).round();
        grid.columns = (2.0 * REACH.0 * step / grid.advance).ceil() as usize;
        grid.rows = (2.0 * REACH.1 * step / grid.height).ceil() as usize;
    }

    fn layout(&self, letter: f64) -> pango::Layout {
        let layout = self.create_pango_layout(None);
        let mut font = pango::FontDescription::from_string("monospace");
        font.set_weight(pango::Weight::Semibold);
        font.set_absolute_size(letter * f64::from(pango::SCALE));
        layout.set_font_description(Some(&font));
        layout
    }

    fn letters(&self, grid: &Grid) -> Vec<Piece> {
        let (step, ..) = self.scale();
        let (wide, tall) = (grid.advance / step, grid.height / step);
        let text = self.imp().text.borrow();
        let mut pieces = raster((grid.columns, grid.rows), (wide, tall), 0.34);
        // They are written in the order in which people read.
        let mut order: Vec<usize> = (0..pieces.len()).collect();
        order.sort_by_key(|index| (pieces[*index].row, pieces[*index].column));
        for (at, index) in order.into_iter().enumerate() {
            pieces[index].letter = match text.as_bytes() {
                [] => LETTERS[noise(index, 1) as usize % LETTERS.len()],
                text => text[at % text.len()],
            };
        }
        pieces
    }

    /// Brings the picture in line with the packages.
    pub fn show(&self, items: &[Item]) {
        let own = self.imp();
        own.count.set(items.len());
        self.cut();
        // Whatever is there already does not have to appear once more.
        let is_fresh = own.is_fresh.take();
        // Packages take their place when they begin, so the logo grows from the inside.
        let mut order: Vec<usize> =
            (0..items.len()).filter(|index| items[*index].state != ItemState::Waiting).collect();
        order.sort_by_key(|index| (items[*index].since.or(items[*index].ended), *index));
        let mut pieces = own.pieces.borrow_mut();
        let now = self.now();
        let share = pieces.len() as f64 / items.len().max(1) as f64;
        let place = |at: usize| (at as f64 * share).round() as usize;
        let mut has_changed = false;
        for (at, index) in order.iter().enumerate() {
            let item = &items[*index];
            let is_build = item.kind == ItemKind::Build;
            let (start, end) = (place(at), place(at + 1).min(pieces.len()));
            let done = start + ((end - start) as f64 * item.fraction()) as usize;
            for (number, piece) in pieces[start..end].iter_mut().enumerate() {
                let fill = match item.state {
                    ItemState::Failed => Fill::Failed,
                    ItemState::Active if start + number >= done => {
                        Fill::Active(item.fraction() as f32, is_build)
                    }
                    _ if is_build => Fill::Build,
                    _ => Fill::Download,
                };
                if piece.fill != fill {
                    let was_active = matches!(piece.fill, Fill::Active(..));
                    let is_active = matches!(fill, Fill::Active(..));
                    if !(was_active && is_active) {
                        // A few of them at once come one after another.
                        piece.since = if is_fresh { 0.0 } else { now + (number as f64 * 0.004).min(0.3) };
                    }
                    piece.fill = fill;
                    has_changed = true;
                }
            }
        }
        if has_changed {
            own.moves_until.set(now + APPEARS + 0.3);
            drop(pieces);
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
    fn scale(&self) -> (f64, f64, f64) {
        let (width, height) = (f64::from(self.width()), f64::from(self.height()));
        ((width / 2.0 / REACH.0).min(height / 2.0 / REACH.1), width / 2.0, height / 2.0)
    }

    fn name_at(&self, x: f64, y: f64) -> Option<String> {
        let own = self.imp();
        let (step, middle_x, middle_y) = self.scale();
        let (x, y) = ((x - middle_x) / step, (y - middle_y) / step);
        let is_here = |piece: &Piece| (piece.x - x).hypot(piece.y - y) < piece.size;
        let piece = own.pieces.borrow().iter().position(is_here)?;
        let owner = own.owners.borrow().windows(2).position(|range| (range[0]..range[1]).contains(&piece))?;
        own.names.borrow().get(owner).cloned()
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        self.cut();
        self.keep_moving();
        let own = self.imp();
        let Some(grid) = own.grid.get() else { return };
        let look = look();
        let palette = &look.palette;
        let now = if look.animations { self.now() } else { f64::MAX };
        let pieces = own.pieces.borrow();
        let left =
            if let Mode::Melting(gone) = own.mode.get() { pieces.len() as f64 * (1.0 - gone) } else { 0.0 };
        let looks = pieces.iter().enumerate().map(|(index, piece)| {
            let left = (left - index as f64) / (pieces.len() as f64 * 0.04);
            self.appearance(grid.emblem, (index, piece), palette, now, left)
        });
        if grid.emblem == Emblem::Letters {
            self.write(snapshot, &grid, pieces.iter().zip(looks), now);
            return;
        }
        let (step, middle_x, middle_y) = self.scale();
        let place = |x: f64, y: f64| (middle_x + x * step, middle_y + y * step);
        // One picture for all colors costs much less than a shape of its own for each.
        let size = graphene::Rect::new(0.0, 0.0, self.width() as f32, self.height() as f32);
        let picture = snapshot.append_cairo(&size);
        let is_plain = grid.emblem == Emblem::Plain;
        if grid.emblem != Emblem::Pixels {
            // The whole logo lies below, for everything that is still missing. A smooth one fades in as a whole.
            let is_whole = is_plain && own.mode.get() == Mode::Done;
            let shown = coarse(((now - own.arrived.get()) / ARRIVES).clamp(0.0, 1.0)) as f32;
            for second in [false, true] {
                let empty = empty(palette, second);
                let main = if second { palette.secondary } else { palette.primary };
                outline(&picture, second, place);
                picture.set_source_color(&if is_whole { empty.mix(main, shown) } else { empty }.rgba(1.0));
                let _ = picture.fill();
            }
            if is_whole {
                return;
            }
        }
        let mut groups: Vec<(gdk::RGBA, Vec<Shape>)> = Vec::new();
        for (piece, look) in pieces.iter().zip(looks) {
            let Some(look) = look else { continue };
            let at = groups.iter().position(|(other, _)| *other == look.color).unwrap_or_else(|| {
                groups.push((look.color, Vec::new()));
                groups.len() - 1
            });
            groups[at].1.push(match grid.emblem {
                Emblem::Pixels => piece.square(look.part),
                _ => piece.triangle(look.part),
            });
        }
        for (color, shapes) in groups {
            for corners in shapes {
                polygon(&picture, corners.into_iter(), place);
            }
            picture.set_source_color(&color);
            let _ = picture.fill();
        }
    }

    /// Color and size of a piece, or nothing where only the background is.
    fn appearance(
        &self,
        emblem: Emblem,
        (index, piece): (usize, &Piece),
        palette: &Palette,
        now: f64,
        left: f64,
    ) -> Option<Look> {
        let own = self.imp();
        let mode = own.mode.get();
        // Triangles lie on the empty logo already.
        let is_loose = matches!(emblem, Emblem::Letters | Emblem::Pixels);
        let is_animated = now < f64::MAX;
        let empty = empty(palette, piece.is_second);
        let tone = |color: Color| if piece.is_second { color.mix(palette.surface, SHADE) } else { color };
        let main = if piece.is_second { palette.secondary } else { palette.primary };
        // Edges of letters are soft, because half of such a letter lies outside.
        let solid = |color: Color| color.rgba((0.45 + 0.55 * coarse(piece.cover.into())) as f32);
        let light = match mode {
            Mode::Looking | Mode::Shining if is_animated => coarse(light(emblem, piece, now)),
            _ => 0.0,
        };
        let fill = match mode {
            Mode::Looking => Fill::Empty,
            Mode::Shining | Mode::Done if piece.fill == Fill::Empty => Fill::Download,
            Mode::Melting(_) if left <= 0.0 => Fill::Empty,
            Mode::Melting(_) => Fill::Download,
            _ => piece.fill,
        };
        let whole = if emblem == Emblem::Pixels { 0.84 } else { 1.0 };
        let color = match fill {
            Fill::Empty if light > 0.0 => {
                // The head of a drop is brighter than what follows.
                let color = empty.mix(main, (light * if is_loose { 1.1 } else { 0.55 }).min(1.0) as f32);
                let color = if is_loose && light > 0.85 { color.mix(palette.on_surface, 0.5) } else { color };
                return Some(Look { color: solid(color), part: whole, is_restless: light > 0.6 });
            }
            Fill::Empty => {
                return is_loose.then(|| Look { color: solid(empty), part: whole, is_restless: false });
            }
            Fill::Active(done, is_build) => {
                let beat = if is_animated { 0.5 + 0.5 * (now * 3.2 + index as f64 * 0.7).sin() } else { 1.0 };
                let color = if is_build { tone(palette.tertiary) } else { main };
                let part = (0.35 + 0.5 * f64::from(done)).min(0.85) * whole;
                let color = color.rgba((0.45 + 0.55 * coarse(beat)) as f32);
                return Some(Look { color, part, is_restless: true });
            }
            Fill::Download => main,
            Fill::Build => tone(palette.tertiary),
            Fill::Failed => palette.error,
        };
        let color = if emblem == Emblem::Triangles && matches!(mode, Mode::Shining | Mode::Done) {
            // Cut like a gem, so that the triangles stay visible when all of them are there.
            color.mix(palette.surface, f32::from(noise(index, 3) as u8 % 4) * 0.05)
        } else {
            color
        };
        // The whole logo appears from the middle to the outside, a job tells the time of each piece.
        let since = if mode == Mode::Done {
            let far = piece.x.hypot(piece.y) / REACH.0;
            let since = own.arrived.get() + ARRIVES * (far * 0.8 + f64::from(noise(index, 2) % 100) * 0.002);
            since.max(piece.since)
        } else {
            piece.since
        };
        let age = if is_animated && matches!(mode, Mode::Growing | Mode::Done) {
            (now - since) / APPEARS
        } else {
            1.0
        };
        if age < 0.0 {
            return is_loose.then(|| Look { color: solid(empty), part: whole, is_restless: false });
        }
        if age < 1.0 {
            let color = palette.on_surface.mix(color, coarse(age) as f32);
            return Some(Look { color: solid(color), part: whole * swing(age), is_restless: age < 0.7 });
        }
        let is_going = matches!(mode, Mode::Melting(_)) && left < 1.0;
        Some(Look {
            color: solid(color.mix(palette.on_surface, (light * 0.5) as f32)),
            // The outermost ones shrink before they go.
            part: if is_going { whole * left } else { whole },
            is_restless: is_going || light > 0.8,
        })
    }

    /// Draws the letters line by line, which is what a graphics card does best.
    fn write<'a>(
        &self,
        snapshot: &gtk::Snapshot,
        grid: &Grid,
        pieces: impl Iterator<Item = (&'a Piece, Option<Look>)>,
        now: f64,
    ) {
        let mut lines: Vec<Vec<Letter>> = vec![vec![None; grid.columns]; grid.rows];
        for (index, (piece, look)) in pieces.enumerate() {
            let Some(look) = look else { continue };
            let turn = (now * 16.0) as usize;
            let letter = if look.is_restless {
                LETTERS[noise(index, turn) as usize % LETTERS.len()]
            } else {
                piece.letter
            };
            lines[piece.row][piece.column] = Some((letter, look.color));
        }
        let left = (f64::from(self.width()) - grid.columns as f64 * grid.advance) / 2.0;
        let top = (f64::from(self.height()) - grid.rows as f64 * grid.height) / 2.0;
        let layout = self.layout(grid.letter);
        let mut drawn = self.imp().lines.borrow_mut();
        drawn.resize_with(grid.rows, Line::default);
        for (row, (letters, line)) in lines.into_iter().zip(&mut *drawn).enumerate() {
            if line.letters != letters {
                line.picture = picture(&layout, &letters);
                line.letters = letters;
            }
            let Some(picture) = &line.picture else { continue };
            snapshot.save();
            snapshot.translate(&graphene::Point::new(left as f32, (top + row as f64 * grid.height) as f32));
            snapshot.append_node(picture);
            snapshot.restore();
        }
    }
}

/// A line of letters, each in its own color.
fn picture(layout: &pango::Layout, letters: &[Letter]) -> Option<gsk::RenderNode> {
    let line = &letters[..=letters.iter().rposition(Option::is_some)?];
    let text: String = line.iter().map(|one| one.map_or(' ', |(letter, _)| char::from(letter))).collect();
    let colors = pango::AttrList::new();
    let mut start = 0;
    for part in line.chunk_by(|one, other| one.map(|one| one.1) == other.map(|other| other.1)) {
        if let Some((_, color)) = part[0] {
            let part_of = |value: f32| (value * 65535.0) as u16;
            let tint = [color.red(), color.green(), color.blue()].map(part_of);
            let mut attributes: [pango::Attribute; 2] = [
                pango::AttrColor::new_foreground(tint[0], tint[1], tint[2]).into(),
                pango::AttrInt::new_foreground_alpha(part_of(color.alpha()).max(1)).into(),
            ];
            for attribute in &mut attributes {
                attribute.set_start_index(start as u32);
                attribute.set_end_index((start + part.len()) as u32);
            }
            attributes.into_iter().for_each(|attribute| colors.insert(attribute));
        }
        start += part.len();
    }
    layout.set_text(&text);
    layout.set_attributes(Some(&colors));
    let snapshot = gtk::Snapshot::new();
    snapshot.append_layout(layout, &gdk::RGBA::WHITE);
    snapshot.to_node()
}

/// Colors come in a few steps only, so that thousands of pieces stay a handful of shapes.
fn coarse(value: f64) -> f64 {
    (value * 8.0).round() / 8.0
}

/// What is not there yet.
fn empty(palette: &Palette, is_second: bool) -> Color {
    let empty = palette.surface_container.mix(palette.outline, 0.45);
    if is_second { empty.mix(palette.surface_container, SHADE) } else { empty }
}

/// How bright the light on a piece is.
fn light(emblem: Emblem, piece: &Piece, now: f64) -> f64 {
    if !matches!(emblem, Emblem::Letters | Emblem::Pixels) {
        // A ring that runs outwards.
        let ring = (now * 0.55).rem_euclid(1.5);
        return (1.0 - ((piece.x.hypot(piece.y) / REACH.0 - ring) / 0.22).abs()).max(0.0);
    }
    // Drops that fall, each column with its own speed.
    let own = f64::from(noise(piece.column, 5) % 1000) / 1000.0;
    let way = 2.0 * REACH.1 + TRAIL + own * 40.0;
    let head = (now * (16.0 + own * 20.0) + own * 977.0).rem_euclid(way) - REACH.1;
    let behind = head - piece.y;
    if (0.0..TRAIL).contains(&behind) { 1.0 - behind / TRAIL } else { 0.0 }
}

/// A number that looks like chance, but is always the same for the same place and time.
fn noise(place: usize, time: usize) -> u32 {
    let mut number = (place as u32).wrapping_mul(0x9e37_79b1) ^ (time as u32).wrapping_mul(0x85eb_ca77);
    number ^= number >> 15;
    number = number.wrapping_mul(0x2c1b_3c6d);
    number ^ (number >> 13)
}

/// The piece that comes to life in this second, if there is one. The next one is always far from the last one.
fn restless(second: usize, count: usize) -> Option<usize> {
    let golden = (second as f64 * 0.618_034).fract();
    (count > 0 && noise(second, 7).is_multiple_of(SELDOM)).then_some((golden * count as f64) as usize)
}

/// A text that is still being decoded: what is known so far, and letters that look for their place.
pub fn decoded(text: &str, part: f64) -> String {
    let count = text.chars().count();
    let known = (count as f64 * part.clamp(0.0, 1.0)) as usize;
    let turn = (glib::monotonic_time() / 60_000) as usize;
    let settle = |(at, letter): (usize, char)| {
        let is_open = at >= known && !letter.is_whitespace();
        if is_open { char::from(LETTERS[noise(at, turn) as usize % LETTERS.len()]) } else { letter }
    };
    text.chars().enumerate().map(settle).collect()
}

/// Goes a little over the goal and comes back.
fn swing(part: f64) -> f64 {
    let back = 1.9;
    let rest = part - 1.0;
    1.0 + (back + 1.0) * rest.powi(3) + back * rest.powi(2)
}

impl Piece {
    fn triangle(&self, part: f64) -> Shape {
        let size = self.size * part;
        let (side, tip) = (size * 0.75_f64.sqrt(), if self.points_down { size } else { -size });
        let base = self.y - tip / 2.0;
        vec![(self.x, self.y + tip), (self.x + side, base), (self.x - side, base)]
    }

    fn square(&self, part: f64) -> Shape {
        let half = self.size * part * 0.5_f64.sqrt();
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(x, y)| (self.x + x * half, self.y + y * half))
            .to_vec()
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

/// Whether a point lies inside the first lambda, whose corners are given.
fn is_inside(corners: &[(f64, f64)], x: f64, y: f64) -> bool {
    let next = corners.iter().cycle().skip(1);
    let crossings = corners
        .iter()
        .zip(next)
        .filter(|((ax, ay), (bx, by))| (*ay > y) != (*by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax);
    crossings.count() % 2 == 1
}

/// Puts the pieces of all lambdas in order: from the inside to the outside, a few neighbours at a time.
fn in_order(mut arms: [Vec<Piece>; 6]) -> Vec<Piece> {
    for arm in &mut arms {
        arm.sort_by(|one, other| one.x.hypot(one.y).total_cmp(&other.x.hypot(other.y)));
    }
    let longest = arms.iter().map(Vec::len).max().unwrap_or(0);
    let mut all = Vec::new();
    for start in (0..longest).step_by(NEIGHBOURS) {
        for arm in &arms {
            all.extend(arm.iter().skip(start).take(NEIGHBOURS));
        }
    }
    all
}

/// The triangles of the logo, each one of the grid split along its sides into this many parts.
fn triangles(parts: usize) -> Vec<Piece> {
    let corners = LAMBDA.map(|(x, y)| (f64::from(x * parts as i32), f64::from(y * parts as i32)));
    let mut arms: [Vec<Piece>; 6] = Default::default();
    for row in 0..27 * parts as i32 {
        for column in -30 * parts as i32..=5 * parts as i32 {
            // They point up and down in turns.
            let points_down = (row + column).rem_euclid(2) == 1;
            let (x, y) = (f64::from(column), f64::from(row) + if points_down { 1.0 } else { 2.0 } / 3.0);
            if !is_inside(&corners, x, y) {
                continue;
            }
            let (x, y) = (x / 3.0_f64.sqrt() / parts as f64, y / parts as f64);
            for (arm, pieces) in arms.iter_mut().enumerate() {
                let ((x, y), is_second) = (turned(x, y, arm as u32), arm % 2 == 1);
                let size = 2.0 / 3.0 / parts as f64;
                let points_down = points_down != is_second;
                pieces.push(Piece { x, y, size, points_down, is_second, cover: 1.0, ..Piece::default() });
            }
        }
    }
    in_order(arms)
}

fn pixels(parts: usize) -> Vec<Piece> {
    let side = PIXEL / parts as f64;
    let count = |reach: f64| (reach * 2.0 / side).ceil() as usize;
    let mut pieces = raster((count(REACH.0), count(REACH.1)), (side, side), 0.5);
    pieces.iter_mut().for_each(|piece| piece.cover = 1.0);
    pieces
}

/// The fields of a table that lie on the logo by at least the given part.
fn raster((columns, rows): (usize, usize), (wide, tall): (f64, f64), least: f32) -> Vec<Piece> {
    const FINE: usize = 5;
    let corners = LAMBDA.map(|(x, y)| (f64::from(x) / 3.0_f64.sqrt(), f64::from(y)));
    let mut arms: [Vec<Piece>; 6] = Default::default();
    for row in 0..rows {
        for column in 0..columns {
            let at = |index: usize, count: usize, side: f64| (index as f64 + 0.5 - count as f64 / 2.0) * side;
            let (x, y) = (at(column, columns, wide), at(row, rows, tall));
            let covers = [0, 1, 2, 3, 4, 5].map(|arm: u32| {
                let points = (0..FINE * FINE).filter(|point| {
                    let (dx, dy) = (at(point % FINE, FINE, wide), at(point / FINE, FINE, tall));
                    // Turned back to the first lambda.
                    let (x, y) = turned(x + dx / FINE as f64, y + dy / FINE as f64, 6 - arm);
                    is_inside(&corners, x, y)
                });
                points.count()
            });
            let (arm, most) =
                covers.iter().copied().enumerate().max_by_key(|(_, count)| *count).unwrap_or_default();
            // Where two lambdas meet, a field belongs to the one that has more of it.
            let cover = covers.iter().sum::<usize>() as f32 / (FINE * FINE) as f32;
            if most > 0 && cover >= least {
                let size = wide.hypot(tall) / 2.0;
                let is_second = arm % 2 == 1;
                arms[arm].push(Piece { x, y, size, is_second, cover, row, column, ..Piece::default() });
            }
        }
    }
    in_order(arms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_fill_the_logo() {
        for parts in [1, 2, 3] {
            let all = triangles(parts);
            assert_eq!(all.len(), 6 * 387 * parts * parts);
            // It is the same all around.
            let (x, y) = all.iter().fold((0.0, 0.0), |sum, one| (sum.0 + one.x, sum.1 + one.y));
            assert!(x.abs() < 1e-6 && y.abs() < 1e-6);
            assert!(all.iter().all(|one| one.x.abs() < REACH.0 && one.y.abs() < REACH.1));
            // Pixels cover the same area as triangles.
            let area = pixels(parts).len() as f64 * (PIXEL / parts as f64).powi(2);
            assert!((area / (6.0 * 387.0 / 3.0_f64.sqrt()) - 1.0).abs() < 0.04, "{area}");
        }
        assert!((swing(1.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn letters_come_to_life_now_and_then() {
        assert_eq!(restless(5, 0), None);
        let places: Vec<usize> = (50_000..50_600).filter_map(|second| restless(second, 900)).collect();
        assert!((100..200).contains(&places.len()), "{}", places.len());
        assert!(places.iter().all(|at| *at < 900));
        assert!(places.windows(2).all(|pair| pair[0].abs_diff(pair[1]) > 9));
    }

    #[test]
    fn a_decoded_text_is_the_text() {
        assert_eq!(decoded("firefox 151", 1.0), "firefox 151");
        assert_eq!(decoded("firefox 151", 0.0).len(), 11);
        assert!(decoded("firefox 151", 0.7).starts_with("firefox "));
    }
}
