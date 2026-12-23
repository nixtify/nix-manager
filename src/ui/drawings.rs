//! Small pictures for numbers.

use gtk::{Align, cairo, prelude::*};

use super::{
    look,
    widgets::{column, label, line, px, pxf},
    words,
};
use crate::{
    engine::{check::now, generations::Generation},
    theme::{Color, Palette},
};

/// A part of a bar: what it is, how much, and its color.
pub struct Part {
    pub name: String,
    pub size: u64,
    pub color: fn(&Palette) -> Color,
}

fn paint(context: &cairo::Context, color: Color, alpha: f32) {
    let color = color.rgba(alpha);
    context.set_source_rgba(
        color.red().into(),
        color.green().into(),
        color.blue().into(),
        color.alpha().into(),
    );
}

fn rounded(context: &cairo::Context, (x, y, width, height): (f64, f64, f64, f64), radius: f64) {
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

/// How many weeks the calendar shows.
const WEEKS: i64 = 26;
const DAY: i64 = 86_400;

/// A calendar of the last months. Every square is a day, and the more new generations it had, the brighter it is.
pub fn calendar(generations: &[Generation]) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().hexpand(true).content_height(px(7.0 * 15.0)).build();
    let offset = gtk::glib::DateTime::now_local().map_or(0, |time| time.utc_offset().as_seconds());
    let day = move |time: i64| (time + offset).div_euclid(DAY);
    let today = day(now());
    // Weeks begin on Monday, and the first day of 1970 was a Thursday.
    let weekday = |day: i64| (day + 3).rem_euclid(7);
    let days: Vec<i64> = generations.iter().map(|one| day(one.created)).collect();
    let count = days.iter().filter(|day| today - **day < WEEKS * 7).count();
    area.set_accessible_role(gtk::AccessibleRole::Img);
    let text = format!("{} in the last half year", words::count(count, "generation"));
    area.update_property(&[gtk::accessible::Property::Label(&text)]);
    let place = move |width: i32, height: i32| {
        let step = (f64::from(width) / WEEKS as f64).min(f64::from(height) / 7.0);
        (step, (f64::from(width) / step).floor().min(53.0) as i64)
    };
    let date_at = move |x: f64, y: f64, width: i32, height: i32| {
        let (step, weeks) = place(width, height);
        let (week, row) = ((x / step) as i64, (y / step) as i64);
        let date = today - weekday(today) - (weeks - 1 - week) * 7 + row;
        (week < weeks && row < 7 && date <= today).then_some(date)
    };
    let shown = days.clone();
    area.set_has_tooltip(true);
    area.connect_query_tooltip(move |area, x, y, _, tooltip| {
        let Some(date) = date_at(f64::from(x), f64::from(y), area.width(), area.height()) else {
            return false;
        };
        let count = shown.iter().filter(|day| **day == date).count();
        let day = words::date(date * DAY - offset + DAY / 2);
        let day = day.split(',').next().unwrap_or_default();
        tooltip.set_text(Some(&format!("{day}: {}", words::count(count, "new generation"))));
        true
    });
    area.set_draw_func(move |_, context, width, height| {
        let look = look();
        let (step, weeks) = place(width, height);
        let side = (step * 0.8).round();
        for week in 0..weeks {
            for row in 0..7 {
                let date = today - weekday(today) - (weeks - 1 - week) * 7 + row;
                if date > today {
                    continue;
                }
                let count = days.iter().filter(|day| **day == date).count();
                let empty = look.palette.surface_highest;
                let color = match count {
                    0 => empty,
                    _ => empty.mix(look.palette.primary, (0.4 + count as f32 * 0.2).min(1.0)),
                };
                let (x, y) = ((week as f64 * step).round(), (row as f64 * step).round());
                rounded(context, (x, y, side, side), f64::from(pxf(3.0) * look.corners));
                paint(context, color, 1.0);
                let _ = context.fill();
            }
        }
    });
    area
}
