//! For widgets that draw themselves: writes single lines of text, keeps what was drawn so that it can be moved, and lets
//! it change softly. Labels would make the window measure itself again whenever they say something else, and a job says
//! something else all the time.

use std::cell::{Cell, RefCell};

use gtk::{gdk, graphene, gsk, pango, prelude::*};

use super::{
    super::{
        motion,
        style::{BODY, CAPTION},
        widgets::{icon_path, pxf},
    },
    arrival::Exit,
};

/// How long something that says something else shows both, in seconds.
const MELTS: f64 = 0.22;

/// Between the parts of a line.
pub const APART: f32 = 10.0;

pub struct Pen {
    name: pango::Layout,
    small: pango::Layout,
}

/// Everything in a line stands on the same base, whatever its size is.
#[derive(Clone, Copy, PartialEq)]
pub enum Size {
    Name,
    /// Numbers, versions and whatever else is said about a name.
    Small,
}

impl Pen {
    pub fn new(widget: &impl IsA<gtk::Widget>) -> Self {
        let layout = |family: Option<&str>, size: f32| {
            let layout = widget.create_pango_layout(None);
            let mut font = widget.pango_context().font_description().unwrap_or_default();
            if let Some(family) = family {
                font.set_family(family);
            }
            font.set_absolute_size(f64::from(pxf(size)).round() * f64::from(pango::SCALE));
            layout.set_font_description(Some(&font));
            layout.set_ellipsize(pango::EllipsizeMode::End);
            layout.set_single_paragraph_mode(true);
            layout
        };
        Self { name: layout(None, BODY), small: layout(Some("monospace"), CAPTION) }
    }

    fn layout(&self, size: Size) -> &pango::Layout {
        if size == Size::Name { &self.name } else { &self.small }
    }

    /// Width and height of a text that has all the room it wants.
    pub fn measure(&self, size: Size, text: &str) -> (f32, f32) {
        let layout = self.layout(size);
        layout.set_text(text);
        layout.set_width(-1);
        let (wide, tall) = layout.pixel_size();
        (wide as f32, tall as f32)
    }

    /// How far below the top of a line its letters stand.
    pub fn base(&self, size: Size) -> f32 {
        self.layout(size).baseline() as f32 / pango::SCALE as f32
    }

    /// Writes into a line that begins at `y`, and says how wide that was. What does not fit gets cut.
    pub fn write(
        &self,
        snapshot: &gtk::Snapshot,
        size: Size,
        text: &str,
        (x, y): (f32, f32),
        room: f32,
        color: gdk::RGBA,
    ) -> f32 {
        let layout = self.layout(size);
        layout.set_text(text);
        layout.set_width((room as i32).max(1) * pango::SCALE);
        snapshot.save();
        snapshot.translate(&graphene::Point::new(x, (y + self.base(Size::Name) - self.base(size)).round()));
        snapshot.append_layout(layout, &color);
        snapshot.restore();
        layout.pixel_size().0 as f32
    }
}

/// A drawing that stays the same for a while. Letters are only set once, however often it is shown and wherever.
#[derive(Default)]
pub struct Kept(RefCell<Option<gsk::RenderNode>>);

impl Kept {
    pub fn forget(&self) {
        self.0.take();
    }

    pub fn show(&self, snapshot: &gtk::Snapshot, draw: impl FnOnce(&gtk::Snapshot)) {
        let mut kept = self.0.borrow_mut();
        if kept.is_none() {
            *kept = picture(draw);
        }
        if let Some(node) = &*kept {
            snapshot.append_node(node);
        }
    }
}

pub fn picture(draw: impl FnOnce(&gtk::Snapshot)) -> Option<gsk::RenderNode> {
    let drawing = gtk::Snapshot::new();
    draw(&drawing);
    drawing.to_node()
}

/// Something that turns into something else. What is the same in both stands still, so only what is new can be seen.
#[derive(Default)]
pub struct Melt {
    before: RefCell<Option<gsk::RenderNode>>,
    passed: Cell<f64>,
}

impl Melt {
    /// Without anything before, it only gets lighter.
    pub fn begin(&self, before: Option<gsk::RenderNode>) {
        self.before.replace(Some(before.unwrap_or_else(|| gsk::ContainerNode::new(&[]).upcast())));
        self.passed.set(0.0);
    }

    pub fn end(&self) {
        self.before.take();
    }

    /// Moves on by some seconds, and says whether something of it has changed.
    pub fn step(&self, seconds: f64) -> bool {
        let melts = self.before.borrow().is_some();
        self.passed.set(self.passed.get() + seconds / MELTS);
        if self.passed.get() >= 1.0 {
            self.end();
        }
        melts
    }

    pub fn show(&self, snapshot: &gtk::Snapshot, draw: impl FnOnce(&gtk::Snapshot)) {
        let Some(before) = &*self.before.borrow() else { return draw(snapshot) };
        snapshot.push_cross_fade(mixed(self.passed.get()));
        snapshot.append_node(before);
        snapshot.pop();
        draw(snapshot);
        snapshot.pop();
    }
}

/// How much of the new one is seen. Two texts in the same place cannot be read, so the middle is over quickly.
fn mixed(passed: f64) -> f64 {
    let part = ((passed - 0.25) * 2.0).clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

/// What has left its place and can still be seen for a moment.
pub struct Ghost {
    node: gsk::RenderNode,
    place: (f64, f64),
    pub exit: Exit,
}

impl Ghost {
    pub fn new(node: gsk::RenderNode, place: (f64, f64)) -> Self {
        Self { node, place, exit: Exit::default() }
    }

    pub fn show(&self, widget: &impl IsA<gtk::Widget>, snapshot: &gtk::Snapshot) {
        let up = self.exit.up() * f64::from(pxf(1.0));
        moved(widget, snapshot, (self.place.0, self.place.1 - up), self.exit.light(), |snapshot| {
            snapshot.append_node(&self.node);
        });
    }
}

/// Draws something at a place and with some light, on whole pixels of the monitor.
pub fn moved(
    widget: &impl IsA<gtk::Widget>,
    snapshot: &gtk::Snapshot,
    (x, y): (f64, f64),
    light: f64,
    draw: impl FnOnce(&gtk::Snapshot),
) {
    if light <= 0.0 {
        return;
    }
    let whole = |far: f64| motion::whole(widget, far) as f32;
    snapshot.save();
    snapshot.translate(&graphene::Point::new(whole(x), whole(y)));
    if light < 1.0 {
        snapshot.push_opacity(light);
        draw(snapshot);
        snapshot.pop();
    } else {
        draw(snapshot);
    }
    snapshot.restore();
}

/// The sign for what is done.
pub fn check(snapshot: &gtk::Snapshot, (x, y): (f32, f32), side: f32, color: &gdk::RGBA) {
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
