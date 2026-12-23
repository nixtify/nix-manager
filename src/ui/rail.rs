//! The line that runs down beside things that happened one after the other, with a dot for each of them.

use gtk::{cairo, prelude::*};

use super::{
    look,
    widgets::{px, pxf},
};
use crate::theme::{Color, Palette};

pub type Paint = fn(&Palette) -> Color;

#[derive(Clone, Copy, PartialEq)]
pub enum Shape {
    Small,
    Full,
    /// Something that is still to come.
    Ring,
    /// The one that matters now.
    Glowing,
}

#[derive(Clone, Copy)]
pub enum Line {
    Nothing,
    Through(Paint),
    /// A part that does not belong to the rest, or not for long.
    Broken(Paint),
}

/// A piece of the line as tall as what stands beside it. The dot is `at` below its upper end.
pub fn rail(width: f32, at: f32, dot: (Shape, Paint), above: Line, below: Line) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().content_width(px(width)).build();
    area.set_accessible_role(gtk::AccessibleRole::Presentation);
    area.set_draw_func(move |_, context, width, height| {
        let x = (f64::from(width) / 2.0).round();
        let (at, height) = (f64::from(px(at)), f64::from(height));
        let radius = f64::from(pxf(match dot.0 {
            Shape::Small => 2.5,
            Shape::Full => 4.0,
            Shape::Ring | Shape::Glowing => 5.0,
        }));
        // The line leaves some air around the dot.
        let air = radius + f64::from(pxf(3.0));
        piece(context, above, x, (0.0, at - air));
        piece(context, below, x, (at + air, height));
        let palette = &look().palette;
        let color = (dot.1)(palette);
        if dot.0 == Shape::Glowing {
            let far = f64::from(pxf(15.0)).min(x);
            let glow = cairo::RadialGradient::new(x, at, radius, x, at, far);
            for (place, alpha) in [(0.0, 0.5), (0.45, 0.16), (1.0, 0.0)] {
                let (red, green, blue) = parts(color);
                glow.add_color_stop_rgba(place, red, green, blue, alpha);
            }
            let _ = context.set_source(&glow);
            circle(context, x, at, far);
            let _ = context.fill();
        }
        paint(context, color);
        let corners = f64::from(look().corners.min(1.0));
        if dot.0 == Shape::Ring {
            let wide = f64::from(pxf(2.0));
            context.set_line_width(wide);
            mark(context, x, at, radius - wide / 2.0, corners);
            let _ = context.stroke();
        } else {
            mark(context, x, at, radius, corners);
            let _ = context.fill();
        }
    });
    area
}

fn parts(color: Color) -> (f64, f64, f64) {
    let color = color.rgba(1.0);
    (color.red().into(), color.green().into(), color.blue().into())
}

fn paint(context: &cairo::Context, color: Color) {
    let (red, green, blue) = parts(color);
    context.set_source_rgb(red, green, blue);
}

fn circle(context: &cairo::Context, x: f64, y: f64, radius: f64) {
    context.new_sub_path();
    context.arc(x, y, radius, 0.0, std::f64::consts::TAU);
}

/// Round, or square where everything else is square too.
fn mark(context: &cairo::Context, x: f64, y: f64, radius: f64, corners: f64) {
    if corners > 0.0 {
        circle(context, x, y, radius);
    } else {
        context.rectangle(x - radius, y - radius, radius * 2.0, radius * 2.0);
    }
}

fn piece(context: &cairo::Context, line: Line, x: f64, (from, to): (f64, f64)) {
    let (color, is_broken) = match line {
        Line::Nothing => return,
        Line::Through(color) => (color, false),
        Line::Broken(color) => (color, true),
    };
    if to <= from {
        return;
    }
    let wide = f64::from(pxf(2.0)).round();
    paint(context, color(&look().palette));
    let step = f64::from(pxf(6.0)).round();
    let mut y = from;
    while y < to {
        let end = if is_broken { (y + step / 2.0).min(to) } else { to };
        context.rectangle(x - wide / 2.0, y, wide, end - y);
        y = if is_broken { y + step } else { to };
    }
    let _ = context.fill();
}
