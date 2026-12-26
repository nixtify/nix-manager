//! The logo of NixOS as something that lives: made of letters, pixels or triangles. In a job every package brings a part
//! of it, so that it grows from the middle while packages arrive, and goes from the outside while they are deleted.

mod ripple;
mod shape;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    time::Duration,
};

use gtk::{cairo, gdk, glib, graphene, gsk, pango, prelude::*, subclass::prelude::*};

use ripple::{Ring, Ripple};
pub use shape::icon;
use shape::{Piece, REACH, Shape, outline, pixels, polygon, raster, triangles};

use super::{look, motion, widgets::px};
use crate::{
    config::Emblem,
    engine::live::{Item, ItemKind, ItemState},
    theme::{Color, Palette},
};

/// How far every other lambda steps back where both have the same color.
const SHADE: f32 = 0.3;
/// How long a piece takes to appear, in seconds.
const APPEARS: f64 = 0.45;
/// How long the whole logo takes to appear when it does so at once.
const ARRIVES: f64 = 0.9;
/// Pictures per second are enough for the slow movements here.
const PAUSE: f64 = 1.0 / 40.0;
/// The time between two pictures at rest. The clock of the window would ask for many times more.
const CALM: Duration = Duration::from_millis(80);
/// The shortest and the longest time between two ripples of its own accord, in seconds.
const RESTS: (f64, f64) = (1.2, 2.8);
/// How long the logo leaves a pointer alone that it has just answered.
const ANSWERS: f64 = 0.45;
/// The letters that Nix uses in the names of the store.
const LETTERS: &[u8; 32] = b"0123456789abcdfghijklmnpqrsvwxyz";
/// Size of a letter where there is room, and the smallest one for jobs with very many packages.
const LETTER: (f32, f64) = (9.5, 7.0);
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

/// A letter with its color, or a gap.
type Letter = Option<(u8, gdk::RGBA)>;

/// One line of letters, and the picture of it. Most lines stay the same from one picture to the next.
#[derive(Default)]
struct Line {
    letters: Vec<Letter>,
    picture: Option<gsk::RenderNode>,
}

/// What the ripples do in one picture: whether a ring runs, and how many pixels the loose pieces are away.
#[derive(Clone, Debug, Default, PartialEq)]
struct Stir {
    has_ring: bool,
    adrift: HashMap<usize, (f64, f64)>,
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
        pub(super) ripples: RefCell<Vec<Ripple>>,
        /// What there was to see of them in the last picture.
        pub(super) stir: RefCell<Stir>,
        /// When the next one comes, and when a pointer may ask for one again.
        pub(super) next: Cell<f64>,
        pub(super) patience: Cell<f64>,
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

    /// Lets something fall into the logo every now and then while it rests, and where a pointer moves over it.
    pub fn stay_awake(&self) {
        motion::repeat(self, Duration::from_millis(500), |logo| {
            let own = logo.imp();
            if logo.now() >= own.next.get().max(own.moves_until.get() + RESTS.0) {
                logo.ripple(Ripple::any);
            }
        });
        let pointer = gtk::EventControllerMotion::new();
        pointer.connect_motion(|pointer, x, y| {
            let Some(logo) = pointer.widget().and_downcast::<Self>() else { return };
            let now = logo.now();
            if now >= logo.imp().patience.get() {
                logo.imp().patience.set(now + ANSWERS);
                let (step, middle_x, middle_y) = logo.scale();
                let place = ((x - middle_x) / step, (y - middle_y) / step);
                logo.ripple(|pieces, now| Ripple::at(pieces, place, now));
            }
        });
        self.add_controller(pointer);
    }

    /// Begins a ripple if the logo rests, and draws until all of them are over.
    fn ripple(&self, begin: impl FnOnce(&[Piece], f64) -> Ripple) {
        let (own, now) = (self.imp(), self.now());
        if own.mode.get() != Mode::Done || now < own.moves_until.get() || !motion::may_play(self) {
            return;
        }
        let ripple = begin(&own.pieces.borrow(), now);
        let rests = RESTS.0 + (RESTS.1 - RESTS.0) * f64::from(noise(now as usize, 7) % 100) / 100.0;
        own.next.set(ripple.end() + rests);
        let is_first = own.ripples.borrow().is_empty();
        own.ripples.borrow_mut().push(ripple);
        if !is_first {
            return;
        }
        let logo = self.downgrade();
        glib::timeout_add_local(CALM, move || {
            let Some(logo) = logo.upgrade() else { return glib::ControlFlow::Break };
            let (own, now) = (logo.imp(), logo.now());
            own.ripples.borrow_mut().retain(|ripple| ripple.end() > now);
            let stir = logo.stir(now);
            // Loose pieces are slow, and often no pixel is different.
            if stir.has_ring || stir != *own.stir.borrow() {
                logo.queue_draw();
            }
            if own.ripples.borrow().is_empty() {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    fn stir(&self, now: f64) -> Stir {
        let own = self.imp();
        if own.mode.get() != Mode::Done {
            return Stir::default();
        }
        let ripples = own.ripples.borrow();
        let (step, ..) = self.scale();
        // Between two pixels they would shimmer.
        let whole = |away: f64| motion::whole(self, away * step);
        let adrift = ripples.iter().flat_map(|ripple| ripple.adrift(now));
        Stir {
            has_ring: ripples.iter().any(|ripple| ripple.ring(now).is_some()),
            adrift: adrift.map(|(index, (x, y))| (index, (whole(x), whole(y)))).collect(),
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
        // A place that is taller than the logo makes no larger letters, or the logo loses its shape.
        let fits = (2.0 * REACH.1 * self.scale().0 / 24.0).max(LETTER.1).min(wish.2 as f64 / 24.0);
        grid.letter = f64::from(super::widgets::pxf(LETTER.0)).round().min(fits).max(3.0);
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
                own.ripples.take();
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
        let (step, middle_x, middle_y) = self.scale();
        let place = |x: f64, y: f64| (middle_x + x * step, middle_y + y * step);
        own.stir.replace(self.stir(now));
        let adrift = &own.stir.borrow().adrift;
        if grid.emblem == Emblem::Letters {
            self.write(snapshot, &grid, pieces.iter().zip(looks), now, adrift);
            return;
        }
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
                let color = if is_whole { empty.mix(main, shown) } else { empty };
                picture.set_source_color(&color.rgba(1.0));
                let _ = picture.fill_preserve();
                let ripples = own.ripples.borrow();
                for ring in ripples.iter().filter(|_| is_whole).filter_map(|ripple| ripple.ring(now)) {
                    let _ = picture.set_source(shadow(&ring, empty, place, step));
                    let _ = picture.fill_preserve();
                }
                picture.new_path();
            }
            if is_whole {
                return;
            }
        }
        let mut groups: Vec<(gdk::RGBA, Vec<Shape>)> = Vec::new();
        for (index, (piece, look)) in pieces.iter().zip(looks).enumerate() {
            let Some(look) = look else { continue };
            let (x, y) = adrift.get(&index).copied().unwrap_or_default();
            let piece = &Piece { x: piece.x + x / step, y: piece.y + y / step, ..*piece };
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
        let stir = |ripple: &Ripple| ripple.at_point((piece.x, piece.y), now);
        let stirred = own.ripples.borrow().iter().map(stir).fold(0.0, f64::max);
        if mode == Mode::Done && stirred > 0.0 {
            // Letters are thin. What is a surface would get a hole.
            let depth = if emblem == Emblem::Letters { 0.9 } else { 0.45 };
            return Some(Look {
                color: solid(color.mix(empty, coarse(stirred) as f32 * depth)),
                part: whole * (1.0 - 0.3 * stirred),
                is_restless: stirred > 0.35,
            });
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
        adrift: &HashMap<usize, (f64, f64)>,
    ) {
        let mut loose = Vec::new();
        let mut lines: Vec<Vec<Letter>> = vec![vec![None; grid.columns]; grid.rows];
        for (index, (piece, look)) in pieces.enumerate() {
            let Some(look) = look else { continue };
            let turn = (now * 16.0) as usize;
            let letter = if look.is_restless {
                LETTERS[noise(index, turn) as usize % LETTERS.len()]
            } else {
                piece.letter
            };
            match adrift.get(&index) {
                Some(away) => loose.push((piece, (letter, look.color), away)),
                None => lines[piece.row][piece.column] = Some((letter, look.color)),
            }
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
            if let Some(picture) = &line.picture {
                put(snapshot, picture, (left, top + row as f64 * grid.height));
            }
        }
        for (piece, letter, (x, y)) in loose {
            let (column, row) = (piece.column as f64 * grid.advance, piece.row as f64 * grid.height);
            if let Some(picture) = picture(&layout, &[Some(letter)]) {
                put(snapshot, &picture, (left + column + x, top + row + y));
            }
        }
    }
}

fn put(snapshot: &gtk::Snapshot, picture: &gsk::RenderNode, (x, y): (f64, f64)) {
    snapshot.save();
    snapshot.translate(&graphene::Point::new(x as f32, y as f32));
    snapshot.append_node(picture);
    snapshot.restore();
}

/// A ring over a logo that is drawn without its pieces, in the color that it lets through.
fn shadow(
    ring: &Ring,
    color: Color,
    place: impl Fn(f64, f64) -> (f64, f64),
    step: f64,
) -> cairo::RadialGradient {
    let (x, y) = place(ring.middle.0, ring.middle.1);
    let (inner, outer) = (ring.from * step, ring.to * step);
    let shadow = cairo::RadialGradient::new(x, y, inner, x, y, outer);
    for (at, depth) in [(0.0, 0.0), (0.5, ring.depth), (1.0, 0.0)] {
        let color = color.rgba(depth as f32);
        let [red, green, blue, alpha] =
            [color.red(), color.green(), color.blue(), color.alpha()].map(f64::from);
        shadow.add_color_stop_rgba(at, red, green, blue, alpha);
    }
    shadow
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swing_ends_where_it_should() {
        assert!((swing(1.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_decoded_text_is_the_text() {
        assert_eq!(decoded("firefox 151", 1.0), "firefox 151");
        assert_eq!(decoded("firefox 151", 0.0).len(), 11);
        assert!(decoded("firefox 151", 0.7).starts_with("firefox "));
    }
}
