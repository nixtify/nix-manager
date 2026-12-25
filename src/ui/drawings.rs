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
use crate::{
    config::{Side, Style, WindowMode},
    theme::{Color, Palette},
};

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

/// New, gone and changed things as small blocks, so many that the largest of all rows fills its place.
pub fn amounts(counts: [usize; 3], most: usize) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().hexpand(true).content_height(px(8.0)).build();
    area.set_valign(Align::Center);
    area.set_accessible_role(gtk::AccessibleRole::Presentation);
    area.set_draw_func(move |_, context, width, height| {
        let look = look();
        let step = f64::from(pxf(8.0)).round();
        let wide = step - f64::from(pxf(2.0)).round();
        if f64::from(width) < step * 12.0 {
            // Too few to say anything.
            return;
        }
        let each = most.max(1) as f64 / ((f64::from(width) / step).floor() - 2.0).clamp(1.0, 40.0);
        let colors = [look.palette.tertiary, look.palette.error, look.palette.secondary];
        let mut at = 0;
        for (count, color) in counts.iter().zip(colors) {
            // Even a single one gets a block, which can make two more than there would be.
            for _ in 0..(*count as f64 / each).ceil() as usize {
                let place = (f64::from(at) * step, 0.0, wide, f64::from(height));
                rounded(context, place, f64::from(pxf(2.0) * look.corners));
                paint(context, color, 0.75);
                let _ = context.fill();
                at += 1;
            }
        }
    });
    area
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

/// The arrangement of the Overview in one of the styles, very small.
pub fn style(style: Style) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().content_height(px(96.0)).build();
    area.set_draw_func(move |_, context, width, height| {
        let look = look();
        let palette = &look.palette;
        let height = f64::from(height);
        let wide = (height * 1.75).min(f64::from(width)).round();
        let left = ((f64::from(width) - wide) / 2.0).round();
        let place = |x: f64, y: f64, w: f64, h: f64| {
            let across = |part: f64| (part * wide).round();
            let down = |part: f64| (part * height).round();
            (left + across(x), down(y), across(w), down(h))
        };
        let fill = |place, radius: f32, color| {
            rounded(context, place, f64::from(pxf(radius) * look.corners));
            paint(context, color, 1.0);
            let _ = context.fill();
        };
        let logo = |x: f64, y: f64, size: f64| {
            let (x, y, _, size) = place(x, y, 0.0, size);
            let _ = context.save();
            context.translate(x, y);
            super::logo::icon(context, size);
            paint(context, palette.primary, 1.0);
            let _ = context.fill();
            let _ = context.restore();
        };
        let words = |x: f64, y: f64, step: f64| {
            for (line, long) in [0.2, 0.15, 0.22, 0.13].into_iter().enumerate() {
                let y = y + line as f64 * step;
                fill(place(x, y, 0.05, 0.035), 1.0, palette.secondary);
                fill(place(x + 0.08, y, long, 0.035), 1.0, palette.on_surface_variant);
            }
        };
        match style {
            Style::Console => {
                let line = f64::from(pxf(1.0)).round().max(1.0);
                let frame = palette.outline.mix(palette.on_surface_variant, 0.4);
                for (x, y, w, h) in [
                    (0.0, 0.03, 0.66, 0.6),
                    (0.7, 0.03, 0.3, 0.27),
                    (0.7, 0.36, 0.3, 0.27),
                    (0.0, 0.7, 0.31, 0.29),
                    (0.35, 0.7, 0.31, 0.29),
                    (0.7, 0.7, 0.3, 0.29),
                ] {
                    let (x, y, w, h) = place(x, y, w, h);
                    let half = line / 2.0;
                    let shape = (x + half, y + half, w - line, h - line);
                    rounded(context, shape, f64::from(pxf(3.0) * look.corners));
                    context.set_line_width(line);
                    paint(context, frame, 1.0);
                    let _ = context.stroke();
                    // The title interrupts the line.
                    let title = f64::from(pxf(4.0)).round();
                    let (start, long) = (x + title, (w * 0.2).max(title * 3.0).round());
                    fill((start, y - title / 2.0, long, title), 0.0, palette.surface);
                    fill(
                        (start + title / 2.0, y - line / 2.0, long - title, line * 2.0),
                        0.0,
                        palette.secondary,
                    );
                }
                logo(0.06, 0.15, 0.38);
                words(0.33, 0.18, 0.09);
                for column in 0..6 {
                    let tall = [0.05, 0.09, 0.07, 0.12, 0.1, 0.14][column];
                    let x = 0.735 + column as f64 * 0.04;
                    fill(place(x, 0.25 - tall, 0.025, tall), 1.0, palette.primary);
                    fill(place(x, 0.58 - tall, 0.025, tall), 1.0, palette.secondary);
                }
            }
            Style::Open => {
                logo(0.1, 0.04, 0.5);
                words(0.52, 0.11, 0.11);
                for part in 0..3 {
                    let x = part as f64 * 0.345;
                    fill(place(x, 0.62, 0.31, 0.04), 1.0, palette.surface_highest);
                    let done = [0.08, 0.14, 0.2][part];
                    fill(place(x, 0.62, done, 0.04), 1.0, palette.secondary);
                }
                for part in 0..4 {
                    let color = if part == 0 { palette.primary } else { palette.surface_highest };
                    fill(place(part as f64 * 0.2575, 0.72, 0.2275, 0.27), 3.0, color);
                }
            }
        }
    });
    area
}

/// A small screen that shows where the window is in one of its forms.
pub fn form(form: WindowMode, side: Side) -> gtk::DrawingArea {
    let area =
        gtk::DrawingArea::builder().content_height(px(if super::narrow() { 66.0 } else { 84.0 })).build();
    area.set_draw_func(move |_, context, width, height| {
        let look = look();
        let palette = &look.palette;
        let height = f64::from(height);
        let wide = (height * 1.6).min(f64::from(width)).round();
        let tall = (wide / 1.6).round();
        let (left, top) = (((f64::from(width) - wide) / 2.0).round(), ((height - tall) / 2.0).round());
        // Everything is a part of the screen.
        let place = |x: f64, y: f64, w: f64, h: f64| {
            let at = |start: f64, part: f64, whole: f64| start + (part * whole).round();
            (at(left, x, wide), at(top, y, tall), (w * wide).round(), (h * tall).round())
        };
        let fill = |place, radius: f32, color, alpha| {
            rounded(context, place, f64::from(pxf(radius) * look.corners));
            paint(context, color, alpha);
            let _ = context.fill();
        };
        fill((left, top, wide, tall), 5.0, palette.surface_highest, 1.0);
        let other = palette.on_surface_variant;
        let (behind, rest) = match form {
            // The others make room for an ordinary window.
            WindowMode::Window => (vec![(0.06, 0.1, 0.42, 0.8)], (0.52, 0.1, 0.42, 0.8)),
            WindowMode::Overlay => {
                (vec![(0.06, 0.1, 0.42, 0.8), (0.52, 0.1, 0.42, 0.8)], (0.2, 0.18, 0.6, 0.64))
            }
            WindowMode::Panel => {
                let x = if side == Side::Left { 0.04 } else { 0.7 };
                (vec![(0.06, 0.1, 0.42, 0.8), (0.52, 0.1, 0.42, 0.8)], (x, 0.06, 0.26, 0.88))
            }
        };
        for (x, y, w, h) in behind {
            fill(place(x, y, w, h), 3.0, other, 0.25);
        }
        let (x, y, w, h) = place(rest.0, rest.1, rest.2, rest.3);
        if form != WindowMode::Window {
            // An edge, so that it stands out from what is behind it.
            let edge = f64::from(pxf(2.0)).round();
            fill((x - edge, y - edge, w + 2.0 * edge, h + 2.0 * edge), 5.0, palette.surface_highest, 1.0);
        }
        fill((x, y, w, h), 3.0, palette.primary, 1.0);
    });
    area
}

/// A row of small lamps below a number. They take the color of the text around them, so they stay visible on every
/// background.
#[derive(Clone)]
pub struct Lamps {
    pub area: gtk::DrawingArea,
    shows: Rc<Cell<Shows>>,
}

/// What a row of lamps shows, in parts of 1.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shows {
    /// It fills up from the left. The next lamp glows.
    Filled(f64),
    /// All of them are there, and at the end so many are hollow. Every lamp is one or the other.
    Hollow(f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Lamp {
    /// With its light, from 0 to 1.
    Lit(f32),
    /// Only its edge is there.
    Hollow,
}

/// Fills a block with the color of the context.
pub fn block(context: &cairo::Context, place: (f64, f64, f64, f64)) {
    rounded(context, place, f64::from(pxf(2.0) * look().corners));
    let _ = context.fill();
}

/// The edge of a block with nothing inside: it is there, but it can go.
pub fn hollow(context: &cairo::Context, (x, y, wide, tall): (f64, f64, f64, f64)) {
    rounded(context, (x + 0.5, y + 0.5, wide - 1.0, tall - 1.0), f64::from(pxf(2.0) * look().corners));
    context.set_line_width(1.0);
    let _ = context.stroke();
}

/// How many lamps a row has, and the least room that each of them needs.
const LAMPS: (usize, f32) = (30, 8.0);

impl Lamps {
    pub fn new() -> Self {
        let area = gtk::DrawingArea::builder().hexpand(true).content_height(px(12.0)).build();
        area.add_css_class("lamps");
        // The words beside it say the same.
        area.set_accessible_role(gtk::AccessibleRole::Presentation);
        let shows = Rc::new(Cell::new(Shows::Filled(0.0)));
        let shown = Rc::clone(&shows);
        area.set_draw_func(move |area, context, width, height| {
            let gap = f64::from(pxf(3.0)).round();
            let wide = f64::from(width) + gap;
            let count = ((wide / f64::from(pxf(LAMPS.1))) as usize).clamp(1, LAMPS.0);
            let step = wide / count as f64;
            let color = area.color();
            let paint = |part: f32| context.set_source_color(&color.with_alpha(color.alpha() * part));
            for (at, lamp) in shown.get().lamps(count).into_iter().enumerate() {
                let (start, end) = ((at as f64 * step).round(), ((at + 1) as f64 * step).round());
                let place = (start, 0.0, end - start - gap, f64::from(height));
                match lamp {
                    Lamp::Lit(light) => {
                        paint(0.18 + 0.82 * light);
                        block(context, place);
                    }
                    Lamp::Hollow => {
                        paint(0.5);
                        hollow(context, place);
                    }
                }
            }
        });
        Self { area, shows }
    }

    /// Lights up a part of them, from the left.
    pub fn fill(&self, part: f64) {
        self.show(Shows::Filled(part));
    }

    /// Lights up all of them, except for a hollow part at the end.
    pub fn hollow(&self, end: f64) {
        self.show(Shows::Hollow(end));
    }

    fn show(&self, shows: Shows) {
        if self.shows.replace(shows) != shows {
            self.area.queue_draw();
        }
    }
}

impl Shows {
    fn lamps(self, count: usize) -> Vec<Lamp> {
        let all = 0..count;
        match self {
            Self::Filled(part) => {
                let light = |at: usize| (part * count as f64 - at as f64).clamp(0.0, 1.0) as f32;
                all.map(|at| Lamp::Lit(light(at))).collect()
            }
            Self::Hollow(end) => {
                // What is there gets at least one, however little it is.
                let least = usize::from(end > 0.0);
                let end = ((end * count as f64).round() as usize).clamp(least, count);
                all.map(|at| if at < count - end { Lamp::Lit(1.0) } else { Lamp::Hollow }).collect()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lamps_say_how_much() {
        assert_eq!(Shows::Filled(0.625).lamps(4), [1.0, 1.0, 0.5, 0.0].map(Lamp::Lit));
        let hollow =
            |part: f64| Shows::Hollow(part).lamps(30).iter().filter(|lamp| **lamp == Lamp::Hollow).count();
        assert_eq!([0.0, 0.001, 0.243, 1.0].map(hollow), [0, 1, 7, 30]);
        assert_eq!(Shows::Hollow(0.5).lamps(2), [Lamp::Lit(1.0), Lamp::Hollow]);
    }
}
