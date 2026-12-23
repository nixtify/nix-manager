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
}

impl Blocks {
    pub fn new(height: f32) -> Self {
        let area = gtk::DrawingArea::builder().hexpand(true).content_height(px(height)).build();
        area.set_accessible_role(gtk::AccessibleRole::ProgressBar);
        let part = Rc::new(Cell::new(0.0));
        let shown = Rc::clone(&part);
        area.set_draw_func(move |_, context, width, height| {
            let look = look();
            let (width, height) = (f64::from(width), f64::from(height));
            let count = (width / f64::from(pxf(11.0))).floor().max(1.0);
            let step = width / count;
            let wide = (step - f64::from(pxf(3.0))).round();
            let done: f64 = shown.get() * count;
            for index in 0..count as usize {
                let full = (done - index as f64).clamp(0.0, 1.0) as f32;
                let color = look.palette.surface_highest.mix(look.palette.primary, full);
                let x = (index as f64 * step).round();
                rounded(context, (x, 0.0, wide, height), f64::from(pxf(2.0) * look.corners));
                paint(context, color, 1.0);
                let _ = context.fill();
            }
        });
        Self { area, part }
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

/// Height of a `Strip` at 100%.
const STRIP: f32 = 10.0;

/// A row of small blocks or shares below a large number. It takes the color of the text around it, so it stays visible on
/// every background. Each part has its share of the width and its light, from 0 to 1.
#[derive(Clone)]
pub struct Strip {
    pub area: gtk::DrawingArea,
    parts: Rc<RefCell<Vec<(f64, f32)>>>,
    /// Blocks are all alike and never wider than this at 100%. Shares fill the whole width.
    widest: Rc<Cell<Option<f32>>>,
}

impl Strip {
    pub fn new() -> Self {
        let area = gtk::DrawingArea::builder().hexpand(true).content_height(px(STRIP)).build();
        area.add_css_class("strip");
        // The words beside it say the same.
        area.set_accessible_role(gtk::AccessibleRole::Presentation);
        let parts: Rc<RefCell<Vec<(f64, f32)>>> = Rc::default();
        let widest: Rc<Cell<Option<f32>>> = Rc::default();
        let (shown, most) = (Rc::clone(&parts), Rc::clone(&widest));
        area.set_draw_func(move |area, context, width, height| {
            let parts = shown.borrow();
            let radius = f64::from(pxf(3.0) * look().corners);
            let gap = f64::from(pxf(3.0)).round();
            let (width, tall) = (f64::from(width) + gap, f64::from(px(STRIP)));
            let top = ((f64::from(height) - tall) / 2.0).round();
            // Where there are too many, the last ones are the most interesting.
            let least = gap * 2.0;
            let parts = parts.iter().filter(|(share, _)| *share > 0.0).collect::<Vec<_>>();
            let parts = &parts[parts.len().saturating_sub((width / least) as usize)..];
            let total: f64 = parts.iter().map(|(share, _)| share).sum();
            let limit = most.get().map_or(f64::MAX, |widest| f64::from(pxf(widest)) + gap);
            let mut wide: Vec<f64> =
                parts.iter().map(|(share, _)| (share / total * width).min(limit).max(least)).collect();
            // Small parts are drawn larger than they are, and the largest one makes room for them.
            let over = (wide.iter().sum::<f64>() - width).max(0.0);
            if let Some(largest) = wide.iter_mut().max_by(|one, other| one.total_cmp(other)) {
                *largest = (*largest - over).max(least);
            }
            let color = area.color();
            let mut start = 0.0;
            for ((_, light), wide) in parts.iter().zip(wide) {
                let (from, to) = (f64::round(start), f64::round(start + wide));
                rounded(context, (from, top, to - from - gap, tall), radius);
                let alpha = color.alpha() * light;
                context.set_source_rgba(
                    color.red().into(),
                    color.green().into(),
                    color.blue().into(),
                    alpha.into(),
                );
                let _ = context.fill();
                start += wide;
            }
        });
        Self { area, parts, widest }
    }

    fn show(&self, parts: Vec<(f64, f32)>, widest: Option<f32>) {
        self.widest.set(widest);
        self.parts.replace(parts);
        self.area.queue_draw();
    }

    /// One small block for each thing.
    pub fn blocks(&self, lights: Vec<f32>) {
        self.show(lights.into_iter().map(|light| (1.0, light)).collect(), Some(14.0));
    }

    /// Parts of a whole.
    pub fn shares(&self, parts: Vec<(f64, f32)>) {
        self.show(parts, None);
    }

    /// How much of something is done.
    pub fn fill(&self, part: f64) {
        const COUNT: usize = 28;
        let light = |at: usize| (part * COUNT as f64 - at as f64).clamp(0.0, 1.0) as f32;
        self.show((0..COUNT).map(|at| (1.0, 0.2 + 0.8 * light(at))).collect(), None);
    }
}
