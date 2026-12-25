//! Writes single lines of text for widgets that draw themselves. Labels would make the window measure itself again
//! whenever they say something else, and a job says something else all the time.

use gtk::{gdk, graphene, gsk, pango, prelude::*};

use super::super::{
    style::{BODY, CAPTION},
    widgets::{icon_path, pxf},
};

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
