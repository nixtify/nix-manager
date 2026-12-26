//! What all drawings of the page have in common: a brush that knows the style, and a mouse that can point at things.

use std::{
    cell::{Cell, OnceCell, RefCell},
    ops::Deref,
    rc::Rc,
};

use gtk::{cairo, glib, graphene, pango, prelude::*, subclass::prelude::*};

use crate::theme::{Color, Palette};
use crate::ui::{
    drawings::{self, paint},
    look,
    widgets::{px, pxf},
};

/// Something that is drawn from numbers, and that can say more about what is under the mouse.
pub trait Drawing: 'static {
    fn draw(&self, brush: &Brush, at: Option<(f64, f64)>);

    /// What is at this place of a picture with this size, in a few words.
    fn say(&self, _size: (f64, f64), _at: (f64, f64)) -> Option<String> {
        None
    }
}

mod imp {
    use super::*;

    type Draw = Box<dyn Fn(&Brush)>;

    /// Shapes come from Cairo. It cannot write in the way that the rest of the window does, so text comes from GTK.
    #[derive(Default)]
    pub struct Canvas {
        pub(super) draw: OnceCell<Draw>,
        /// The least height in pixels.
        pub(super) least: Cell<i32>,
        /// The width that it takes where there is room for it.
        pub(super) wanted: Cell<i32>,
        pub(super) resized: OnceCell<Rc<dyn Fn(i32)>>,
        width: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "NixManagerCanvas";
        type Type = super::Canvas;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("canvas");
        }
    }

    impl ObjectImpl for Canvas {}

    impl WidgetImpl for Canvas {
        fn measure(&self, orientation: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            if orientation == gtk::Orientation::Vertical {
                (self.least.get(), self.least.get(), -1, -1)
            } else {
                (0, self.wanted.get(), -1, -1)
            }
        }

        fn size_allocate(&self, width: i32, _: i32, _: i32) {
            if self.width.replace(width) != width
                && let Some(resized) = self.resized.get()
            {
                // Nothing can be changed while the window is being laid out.
                let resized = Rc::clone(resized);
                glib::idle_add_local_once(move || resized(width));
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let canvas = self.obj();
            let (width, height) = (canvas.width(), canvas.height());
            let Some(draw) = self.draw.get().filter(|_| width > 0 && height > 0) else { return };
            let context = snapshot.append_cairo(&graphene::Rect::new(0.0, 0.0, width as f32, height as f32));
            let brush = Brush::new(&canvas, &context, (width.into(), height.into()));
            draw(&brush);
            let texts = brush.texts.take();
            for (layout, (x, y), color) in texts {
                snapshot.save();
                snapshot.translate(&graphene::Point::new(x as f32, y as f32));
                snapshot.append_layout(&layout, &color.rgba(1.0));
                snapshot.restore();
            }
        }
    }
}

glib::wrapper! {
    pub struct Canvas(ObjectSubclass<imp::Canvas>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for Canvas {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl Canvas {
    /// Asks for this width. It gets less while a pane becomes smaller, until everything in it fits again.
    pub fn want(&self, width: i32) {
        if self.imp().wanted.replace(width) != width {
            self.queue_resize();
        }
    }
}

/// The widget of a drawing.
pub struct Picture<D> {
    pub area: Canvas,
    drawing: Rc<D>,
    /// Where the mouse is.
    at: Rc<Cell<Option<(f64, f64)>>>,
    said: Rc<dyn Fn(Option<String>)>,
}

impl<D> Deref for Picture<D> {
    type Target = D;

    fn deref(&self) -> &D {
        &self.drawing
    }
}

impl<D: Drawing> Picture<D> {
    /// The least height is at 100%. It takes more where there is more. `said` gets what the drawing says about the
    /// place under the mouse, and nothing when the mouse is gone.
    pub fn new(drawing: D, least: f32, said: impl Fn(Option<String>) + 'static) -> Rc<Self> {
        let area = Canvas::default();
        area.set_hexpand(true);
        area.imp().least.set(px(least));
        // The numbers beside it say the same in words.
        area.set_accessible_role(gtk::AccessibleRole::Presentation);
        let picture =
            Rc::new(Self { area, drawing: Rc::new(drawing), at: Rc::default(), said: Rc::new(said) });
        let (shown, at) = (Rc::clone(&picture.drawing), Rc::clone(&picture.at));
        let draw = move |brush: &Brush| shown.draw(brush, at.get());
        let _ = picture.area.imp().draw.set(Box::new(draw));
        let mouse = gtk::EventControllerMotion::new();
        let pointed = Rc::downgrade(&picture);
        let point = move |at: Option<(f64, f64)>| {
            if let Some(picture) = pointed.upgrade() {
                picture.at.set(at);
                if at.is_none() {
                    (picture.said)(None);
                }
                picture.refresh();
            }
        };
        let (enter, leave) = (point.clone(), point.clone());
        mouse.connect_enter(move |_, x, y| enter(Some((x, y))));
        mouse.connect_motion(move |_, x, y| point(Some((x, y))));
        mouse.connect_leave(move |_| leave(None));
        picture.area.add_controller(mouse);
        picture
    }

    /// Runs whenever the picture has got another width, as soon as other things can change because of that.
    pub fn when_resized(&self, resized: impl Fn(i32) + 'static) {
        let _ = self.area.imp().resized.set(Rc::new(resized));
    }

    /// There are other numbers, or the mouse is somewhere else.
    pub fn refresh(&self) {
        if let Some(at) = self.at.get() {
            let size = (self.area.width().into(), self.area.height().into());
            (self.said)(self.drawing.say(size, at));
        }
        self.area.queue_draw();
    }
}

pub type Paint = fn(&Palette) -> Color;

/// Draws in the colors and with the corners of the theme. All lengths are in pixels of the interface size.
pub struct Brush<'a> {
    canvas: &'a Canvas,
    context: &'a cairo::Context,
    pub palette: Palette,
    pub width: f64,
    pub height: f64,
    /// They come on top of everything else.
    texts: RefCell<Vec<Text>>,
}

/// What it says, where its upper left corner is, and its color.
type Text = (pango::Layout, (f64, f64), Color);

/// At which side of a place a text stands.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// It begins there.
    After,
    /// It ends there.
    Before,
    Around,
}

/// How tall a line of small text is, with the space around it.
pub const TEXT: f32 = 18.0;

/// A length for drawings, in whole pixels.
pub fn whole(value: f32) -> f64 {
    f64::from(pxf(value)).round().max(1.0)
}

impl<'a> Brush<'a> {
    fn new(canvas: &'a Canvas, context: &'a cairo::Context, (width, height): (f64, f64)) -> Self {
        Self { canvas, context, palette: look().palette.clone(), width, height, texts: RefCell::default() }
    }

    /// The color of something that is there, but has nothing in it.
    pub fn empty(&self) -> Color {
        self.palette.surface_highest.mix(self.palette.surface_container, 0.35)
    }

    /// From empty to all of a color.
    pub fn tone(&self, color: Color, part: f64) -> Color {
        self.palette.surface_highest.mix(color, part.clamp(0.0, 1.0) as f32)
    }

    pub fn block(&self, place: (f64, f64, f64, f64), color: Color) {
        paint(self.context, color, 1.0);
        drawings::block(self.context, place);
    }

    /// The edge of a block with nothing inside.
    pub fn hollow(&self, place: (f64, f64, f64, f64), color: Color) {
        paint(self.context, color, 1.0);
        drawings::hollow(self.context, place);
    }

    /// One pixel tall.
    pub fn line(&self, (start, end): (f64, f64), y: f64, color: Color) {
        self.context.rectangle(start, y.floor(), (end - start).max(0.0), 1.0);
        paint(self.context, color, 1.0);
        let _ = self.context.fill();
    }

    /// The middle of the text is at the height `y`.
    pub fn text(&self, text: &str, side: Side, (x, y): (f64, f64), color: Color) {
        let layout = self.canvas.create_pango_layout(Some(text));
        let (width, height) = extent(&layout);
        let x = match side {
            Side::After => x,
            Side::Before => x - width,
            Side::Around => x - width / 2.0,
        };
        self.texts.borrow_mut().push((layout, (x.round(), (y - height / 2.0).round()), color));
    }

    /// How much room a text takes.
    pub fn size(&self, text: &str) -> (f64, f64) {
        extent(&self.canvas.create_pango_layout(Some(text)))
    }
}

fn extent(layout: &pango::Layout) -> (f64, f64) {
    let (width, height) = layout.pixel_size();
    (width.into(), height.into())
}

/// Equal parts next to each other with a gap between them, flush at both ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Steps {
    pub count: usize,
    start: f64,
    step: f64,
    gap: f64,
}

impl Steps {
    /// As many as fit into this part of the width. A part with its gap wants to be `step` wide.
    pub fn fitting((start, end): (f64, f64), step: f64, gap: f64) -> Self {
        let count = ((end - start + gap) / step).floor().max(1.0);
        Self { count: count as usize, start, step: (end - start + gap) / count, gap }
    }

    /// Just so many, wider or thinner. Where they get too thin for a gap, there is none.
    pub fn shared((start, end): (f64, f64), count: usize) -> Self {
        let count = count.max(1);
        let gap = |step: f64| (step * 0.28).floor().clamp(if step < 3.0 { 0.0 } else { 1.0 }, whole(3.0));
        let gap = gap((end - start) / count as f64);
        Self { count, start, step: (end - start + gap) / count as f64, gap }
    }

    /// Where a part begins, and how wide it is.
    pub fn part(&self, at: usize) -> (f64, f64) {
        let edge = |at: usize| (self.start + at as f64 * self.step).round();
        (edge(at), (edge(at + 1) - self.gap - edge(at)).max(1.0))
    }

    /// Which part is here. The gap belongs to the one before it.
    pub fn at(&self, x: f64) -> Option<usize> {
        let at = ((x - self.start) / self.step).floor();
        (at >= 0.0 && at < self.count as f64).then_some(at as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_are_flush_at_both_ends() {
        let steps = Steps::fitting((10.0, 107.0), 8.0, 3.0);
        assert_eq!(steps.count, 12);
        assert_eq!(steps.part(0).0, 10.0);
        let (start, width) = steps.part(11);
        assert_eq!(start + width, 107.0);
        assert_eq!(
            (steps.at(9.0), steps.at(10.0), steps.at(106.0), steps.at(120.0)),
            (None, Some(0), Some(11), None)
        );
        let steps = Steps::shared((10.0, 107.0), 12);
        assert_eq!((steps.count, steps.gap, steps.part(11)), (12, 2.0, (101.0, 6.0)));
        assert_eq!(Steps::shared((0.0, 90.0), 45).gap, 0.0);
        // Without any room there is still one.
        assert_eq!(Steps::fitting((0.0, 2.0), 8.0, 3.0).count, 1);
    }
}
