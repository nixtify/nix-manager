//! Small pictures for numbers.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk::{Align, cairo, prelude::*};

use super::{
    look,
    widgets::{column, label, line, px, pxf},
    words,
};
use crate::theme::{Color, Palette};

/// A part of a bar: what it is, how much, and its color.
pub struct Part {
    pub name: String,
    pub size: u64,
    pub color: fn(&Palette) -> Color,
}

pub fn paint(context: &cairo::Context, color: Color, alpha: f32) {
    let color = color.rgba(alpha);
    context.set_source_rgba(
        color.red().into(),
        color.green().into(),
        color.blue().into(),
        color.alpha().into(),
    );
}

pub fn rounded(context: &cairo::Context, (x, y, width, height): (f64, f64, f64, f64), radius: f64) {
    use std::f64::consts::PI;
    let radius = radius.min(width / 2.0).min(height / 2.0);
    context.new_sub_path();
    context.arc(x + width - radius, y + radius, radius, -PI / 2.0, 0.0);
    context.arc(x + width - radius, y + height - radius, radius, 0.0, PI / 2.0);
    context.arc(x + radius, y + height - radius, radius, PI / 2.0, PI);
    context.arc(x + radius, y + radius, radius, PI, 1.5 * PI);
    context.close_path();
}

/// One bar in several colors. What is so small that nobody would see it still gets a thin line.
pub fn bar(parts: Vec<Part>, height: f32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().hexpand(true).content_height(px(height)).build();
    let words: Vec<String> =
        parts.iter().map(|part| format!("{}: {}", part.name, words::size(part.size))).collect();
    area.set_accessible_role(gtk::AccessibleRole::Img);
    area.update_property(&[gtk::accessible::Property::Label(&words.join(", "))]);
    area.set_draw_func(move |_, context, width, height| {
        let look = look();
        let (width, height) = (f64::from(width), f64::from(height));
        rounded(context, (0.0, 0.0, width, height), f64::from(pxf(6.0) * look.corners));
        context.clip();
        paint(context, look.palette.surface_highest, 1.0);
        let _ = context.paint();
        let total = parts.iter().map(|part| part.size).sum::<u64>().max(1) as f64;
        let gap = f64::from(pxf(2.0)).round();
        let mut start = 0.0;
        for part in parts.iter().filter(|part| part.size > 0) {
            let wide = (part.size as f64 / total * width).max(gap * 2.0);
            paint(context, (part.color)(&look.palette), 1.0);
            context.rectangle(start, 0.0, wide - gap, height);
            let _ = context.fill();
            start += wide;
        }
    });
    area
}

/// Says which color is what.
pub fn legend(name: &str, detail: &str, color: fn(&Palette) -> Color) -> gtk::Box {
    let row = line(10.0);
    let dot = gtk::DrawingArea::builder().content_width(px(12.0)).content_height(px(12.0)).build();
    dot.set_valign(Align::Center);
    dot.set_draw_func(move |_, context, width, height| {
        let look = look();
        let shape = (0.0, 0.0, f64::from(width), f64::from(height));
        rounded(context, shape, f64::from(pxf(4.0) * look.corners));
        paint(context, color(&look.palette), 1.0);
        let _ = context.fill();
    });
    row.append(&dot);
    let words = column(0.0);
    words.append(&label(detail, &["version"]));
    words.append(&label(name, &["caption"]));
    row.append(&words);
    row
}

/// One thin bar that says how large something is compared to the largest one.
pub fn meter(part: f64) -> gtk::ProgressBar {
    let meter = gtk::ProgressBar::builder().fraction(part.clamp(0.0, 1.0)).valign(Align::Center).build();
    meter.add_css_class("usage");
    meter
}

/// A bar of small blocks, for something that people watch while it fills up. The next block glows.
pub struct Blocks {
    pub area: gtk::DrawingArea,
    part: Rc<Cell<f64>>,
    color: Rc<Cell<Paint>>,
}

type Paint = fn(&Palette) -> Color;

impl Blocks {
    pub fn new(height: f32) -> Self {
        let area = gtk::DrawingArea::builder().hexpand(true).content_height(px(height)).build();
        area.set_accessible_role(gtk::AccessibleRole::ProgressBar);
        let part = Rc::new(Cell::new(0.0));
        let color: Rc<Cell<Paint>> = Rc::new(Cell::new(|palette| palette.primary));
        let (shown, main) = (Rc::clone(&part), Rc::clone(&color));
        area.set_draw_func(move |_, context, width, height| {
            let look = look();
            let main = main.get()(&look.palette);
            // The last block ends where the bar does.
            let (width, height) = (f64::from(width) + f64::from(pxf(3.0)), f64::from(height));
            let count = (width / f64::from(pxf(11.0))).floor().max(1.0);
            let step = width / count;
            let wide = (step - f64::from(pxf(3.0))).round();
            let done: f64 = shown.get() * count;
            for index in 0..count as usize {
                let full = (done - index as f64).clamp(0.0, 1.0) as f32;
                let color = look.palette.surface_highest.mix(main, full);
                let x = (index as f64 * step).round();
                rounded(context, (x, 0.0, wide, height), f64::from(pxf(2.0) * look.corners));
                paint(context, color, 1.0);
                let _ = context.fill();
            }
        });
        Self { area, part, color }
    }

    /// Another color than the usual one.
    pub fn tint(&self, color: Paint) {
        self.color.set(color);
        self.area.queue_draw();
    }

    pub fn show(&self, part: f64) {
        if (self.part.replace(part) - part).abs() > 0.0005 {
            self.area.update_property(&[gtk::accessible::Property::ValueNow(part)]);
            self.area.queue_draw();
        }
    }
}

/// How something went over the last minutes, one column for each number. The newest is on the right.
pub struct Graph {
    pub area: gtk::DrawingArea,
    values: Rc<RefCell<Vec<f64>>>,
}

impl Graph {
    pub fn new(height: f32, color: fn(&Palette) -> Color) -> Self {
        let area = gtk::DrawingArea::builder().hexpand(true).content_height(px(height)).build();
        let values: Rc<RefCell<Vec<f64>>> = Rc::default();
        let shown = Rc::clone(&values);
        area.set_draw_func(move |_, context, width, height| {
            let look = look();
            let values = shown.borrow();
            let (width, height) = (f64::from(width), f64::from(height));
            let step = f64::from(pxf(8.0)).round();
            let wide = step - f64::from(pxf(3.0)).round();
            let count = (width / step).floor() as usize;
            let most = values.iter().copied().fold(f64::MIN_POSITIVE, f64::max);
            let start = width - count as f64 * step;
            let least = f64::from(pxf(3.0));
            for column in 0..count {
                // From the right to the left, so the oldest ones fall out.
                let value =
                    values.len().checked_sub(count - column).map_or(0.0, |index| values[index] / most);
                let tall = (value * height).max(least);
                let place = (start + column as f64 * step, height - tall, wide, tall);
                rounded(context, place, f64::from(pxf(2.0) * look.corners));
                let age = column as f32 / count as f32;
                let color = if value > 0.0 {
                    look.palette.surface_highest.mix(color(&look.palette), 0.25 + 0.75 * age)
                } else {
                    look.palette.surface_highest
                };
                paint(context, color, 1.0);
                let _ = context.fill();
            }
        });
        Self { area, values }
    }

    pub fn show(&self, values: &[f64]) {
        if *self.values.borrow() != values {
            self.values.replace(values.to_vec());
            self.area.queue_draw();
        }
    }
}

/// A row of small lamps below a number. It takes the color of the text around it, so it stays visible on every
/// background. Each lamp has its own light, from 0 to 1.
#[derive(Clone)]
pub struct Lamps {
    pub area: gtk::DrawingArea,
    lights: Rc<RefCell<Vec<f32>>>,
}

/// How many lamps a row has.
const LAMPS: usize = 30;

impl Lamps {
    pub fn new() -> Self {
        let area = gtk::DrawingArea::builder().hexpand(true).content_height(px(12.0)).build();
        area.add_css_class("lamps");
        // The words beside it say the same.
        area.set_accessible_role(gtk::AccessibleRole::Presentation);
        let lights: Rc<RefCell<Vec<f32>>> = Rc::default();
        let shown = Rc::clone(&lights);
        area.set_draw_func(move |area, context, width, height| {
            let lights = shown.borrow();
            let gap = f64::from(pxf(3.0)).round();
            let step = (f64::from(width) + gap) / lights.len().max(1) as f64;
            let color = area.color();
            for (at, light) in lights.iter().enumerate() {
                let (start, end) = ((at as f64 * step).round(), ((at + 1) as f64 * step).round());
                let place = (start, 0.0, end - start - gap, f64::from(height));
                rounded(context, place, f64::from(pxf(2.0) * look().corners));
                let alpha = color.alpha() * (0.18 + 0.82 * light);
                context.set_source_rgba(
                    color.red().into(),
                    color.green().into(),
                    color.blue().into(),
                    alpha.into(),
                );
                let _ = context.fill();
            }
        });
        Self { area, lights }
    }

    /// Lights up parts of a whole, one after another from the left. Each has a size, where 1 is all lamps, and a light.
    pub fn show(&self, parts: &[(f64, f32)]) {
        let light = |lamp: usize| {
            let (from, to) = (lamp as f64 / LAMPS as f64, (lamp + 1) as f64 / LAMPS as f64);
            let mut start = 0.0;
            let mut sum = 0.0;
            for (size, light) in parts {
                let inside = (to.min(start + size) - from.max(start)).max(0.0) * LAMPS as f64;
                sum += inside as f32 * light;
                start += size;
            }
            sum
        };
        self.lights.replace((0..LAMPS).map(light).collect());
        self.area.queue_draw();
    }
}
