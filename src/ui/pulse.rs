//! The live numbers of the computer. Each has columns of small lamps, as on the front of a stereo: a new column springs up
//! every second, and near the limit it turns to the warning color and swings over the edge.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};

use gtk::{Align, cairo, glib, prelude::*};

use super::{
    look,
    mosaic::{Mosaic, Plan},
    motion::{self, Spring},
    widgets::{background, column, label, line, px, pxf},
    words,
};
use crate::{
    engine::vitals::{Vitals, Watch},
    theme::Color,
};

const EVERY: Duration = Duration::from_secs(1);
/// Two looks shortly after each other, so that the first numbers do not take a second.
const FIRST: Duration = Duration::from_millis(300);
/// More columns than this fit on no monitor.
const KEPT: usize = 240;
/// From here on a part of the computer is close to its limit.
const HIGH: f64 = 0.85;
/// Less traffic than this does not fill the picture, or silence would look like a storm.
const QUIET: f64 = 2_000_000.0;
/// Room above the edge for columns that swing over, in lamps.
const OVER: f64 = 1.0;
/// A lamp with its gap.
const LAMP: (f32, f32) = (7.0, 5.0);

#[derive(Clone)]
struct Columns(Rc<State>);

struct State {
    area: gtk::DrawingArea,
    /// Newest last.
    values: RefCell<VecDeque<f64>>,
    newest: Spring,
    /// What a full column stands for. Without it, the largest one that is visible.
    full: Option<f64>,
    moves: Cell<bool>,
}

impl Columns {
    fn new(full: Option<f64>) -> Self {
        let area = gtk::DrawingArea::builder().hexpand(true).vexpand(true).content_height(px(28.0)).build();
        // The number beside it says the same in words.
        area.set_accessible_role(gtk::AccessibleRole::Presentation);
        let state = State {
            area,
            values: RefCell::default(),
            newest: Spring::default(),
            full,
            moves: Cell::default(),
        };
        let columns = Self(Rc::new(state));
        let shown = Rc::downgrade(&columns.0);
        columns.0.area.set_draw_func(move |_, context, width, height| {
            if let Some(state) = shown.upgrade() {
                state.draw(context, f64::from(width), f64::from(height));
            }
        });
        columns
    }

    fn push(&self, value: f64) {
        let state = &self.0;
        {
            let mut values = state.values.borrow_mut();
            values.push_back(value);
            if values.len() > KEPT {
                values.pop_front();
            }
        }
        state.area.queue_draw();
        if !look().animations {
            state.newest.jump(1.0);
            return;
        }
        state.newest.jump(0.0);
        if !state.moves.replace(true) {
            let state = Rc::downgrade(state);
            motion::run(&self.0.area, move |area, seconds| {
                let Some(state) = state.upgrade() else { return false };
                let last = state.values.borrow().back().copied().unwrap_or(0.0);
                let is_high = state.full.is_some_and(|full| last / full > HIGH);
                let moves = state.newest.step(1.0, seconds, 260.0, if is_high { 0.65 } else { 0.2 });
                area.queue_draw();
                state.moves.set(moves);
                moves
            });
        }
    }

    fn forget(&self) {
        self.0.values.borrow_mut().clear();
    }
}

impl State {
    fn draw(&self, context: &cairo::Context, width: f64, height: f64) {
        let look = look();
        let palette = &look.palette;
        let gap = f64::from(pxf(2.0)).round().max(1.0);
        let (step, rise) = (f64::from(pxf(LAMP.0)).round(), f64::from(pxf(LAMP.1)).round());
        let count = ((width + gap) / step).floor().max(1.0) as usize;
        let rows = ((height / rise).floor() - OVER).max(1.0);
        // Flush with the text on the left, and with the edge on the right.
        let step = (width + gap) / count as f64;
        let values = self.values.borrow();
        let visible = values.iter().rev().take(count);
        let full = self.full.unwrap_or_else(|| visible.clone().copied().fold(QUIET, f64::max));
        let paint = |color: Color, alpha: f32| {
            let color = color.rgba(alpha);
            context.set_source_rgba(
                color.red().into(),
                color.green().into(),
                color.blue().into(),
                color.alpha().into(),
            );
        };
        let lamp = |back: usize, row: f64| {
            let x = (width + gap - (back + 1) as f64 * step).round();
            let next = (width + gap - back as f64 * step).round();
            context.rectangle(x, height - (row + 1.0) * rise + gap, next - x - gap, rise - gap);
        };
        // The lowest row is always there, so that silence is a line and not a hole.
        for back in 0..count {
            lamp(back, 0.0);
        }
        paint(palette.surface_highest.mix(palette.outline, 0.5), 1.0);
        let _ = context.fill();
        for (back, value) in visible.enumerate() {
            let part = value / full * if back == 0 { self.newest.at().max(0.0) } else { 1.0 };
            let lit = (part * rows).min(rows + OVER);
            // Older columns fade, down to a third.
            let fresh = 1.0 - 0.65 * (back as f32 / count as f32);
            let mut row = 0.0;
            while row < lit {
                let place = row / rows;
                let color = if self.full.is_some() && place >= HIGH {
                    palette.error
                } else {
                    palette.secondary.mix(palette.primary, (place / HIGH) as f32)
                };
                // The topmost lamp shows by its light how far it is.
                let light = (lit - row).min(1.0) as f32;
                lamp(back, row);
                paint(color, fresh * light);
                let _ = context.fill();
                row += 1.0;
            }
        }
    }
}

/// A name, a number, the columns, and a few words below them.
struct Gauge {
    whole: gtk::Box,
    figure: gtk::Label,
    detail: gtk::Label,
    columns: Columns,
}

impl Gauge {
    fn new(name: &str, full: Option<f64>) -> Self {
        let whole = column(6.0);
        let head = line(8.0);
        let title = label(name, &["key"]);
        title.set_valign(Align::Baseline);
        let detail = label("", &["caption", "version"]);
        detail.set_hexpand(true);
        detail.set_valign(Align::Baseline);
        let figure = label("", &["reading"]);
        figure.set_valign(Align::Baseline);
        figure.set_ellipsize(gtk::pango::EllipsizeMode::None);
        for part in [&title, &detail, &figure] {
            head.append(part);
        }
        whole.append(&head);
        let columns = Columns::new(full);
        whole.append(&columns.0.area);
        Self { whole, figure, detail, columns }
    }

    fn show(&self, value: f64, figure: &str, detail: &str) {
        self.columns.push(value);
        self.figure.set_label(figure);
        self.detail.set_label(detail);
        let is_high = self.columns.0.full.is_some_and(|full| value / full > HIGH);
        if is_high { self.figure.add_css_class("bad") } else { self.figure.remove_css_class("bad") }
    }
}

const PLANS: [Plan; 3] = [
    Plan { from: 900.0, map: &["pmdn"] },
    Plan { from: 440.0, map: &["pm", "dn"] },
    Plan { from: 0.0, map: &["p", "m", "d", "n"] },
];

/// Processor, memory, disk and network, for as long as somebody can see them.
pub struct Live {
    pub widget: Mosaic,
    gauges: [Gauge; 4],
    watch: Arc<Mutex<Watch>>,
    /// Grows whenever the widget comes or goes, so that an older clock notices that it is no longer wanted.
    turn: Cell<u32>,
}

impl Live {
    pub fn new() -> Rc<Self> {
        let gauges = [
            Gauge::new("Processor", Some(1.0)),
            Gauge::new("Memory", Some(1.0)),
            Gauge::new("Disk", None),
            Gauge::new("Network", None),
        ];
        let widget = Mosaic::new(&PLANS, 18.0);
        widget.set_vexpand(true);
        for (letter, gauge) in "pmdn".chars().zip(&gauges) {
            widget.put(letter, &gauge.whole);
        }
        let live = Rc::new(Self { widget, gauges, watch: Arc::default(), turn: Cell::default() });
        let shown = Rc::downgrade(&live);
        live.widget.connect_map(move |_| {
            if let Some(live) = shown.upgrade() {
                // What happened in between is not known, so the columns begin anew.
                live.gauges.iter().for_each(|gauge| gauge.columns.forget());
                live.watch.lock().map(|mut watch| *watch = Watch::default()).ok();
                live.turn.set(live.turn.get() + 1);
                live.look(live.turn.get(), true);
            }
        });
        let hidden = Rc::downgrade(&live);
        live.widget.connect_unmap(move |_| {
            if let Some(live) = hidden.upgrade() {
                live.turn.set(live.turn.get() + 1);
            }
        });
        live
    }

    /// Looks once, and again after a while. Some sensors take their time, so this happens on another thread.
    fn look(self: &Rc<Self>, turn: u32, is_first: bool) {
        let watch = Arc::clone(&self.watch);
        let live = Rc::downgrade(self);
        background(
            move || watch.lock().ok().and_then(|mut watch| watch.look()),
            move |vitals| {
                let Some(live) = live.upgrade().filter(|live| live.turn.get() == turn) else { return };
                if let Some(vitals) = vitals {
                    live.show(&vitals);
                }
                let next = Rc::downgrade(&live);
                glib::timeout_add_local_once(if is_first { FIRST } else { EVERY }, move || {
                    if let Some(live) = next.upgrade().filter(|live| live.turn.get() == turn) {
                        live.look(turn, false);
                    }
                });
            },
        );
    }

    fn show(&self, vitals: &Vitals) {
        let [processor, memory, disk, network] = &self.gauges;
        let percent = |part: f64| format!("{:.0} %", part * 100.0);
        let warmth = vitals.temperature.map(|degrees| format!("{degrees:.0} °C")).unwrap_or_default();
        processor.show(vitals.processor, &percent(vitals.processor), &warmth);
        let (used, all) = vitals.memory;
        let part = used as f64 / all.max(1) as f64;
        memory.show(part, &percent(part), &format!("{} of {}", words::size(used), words::size(all)));
        for (gauge, coming, going) in
            [(disk, vitals.read, vitals.written), (network, vitals.received, vitals.sent)]
        {
            let signs = if std::ptr::eq(gauge, disk) { ["read", "written"] } else { ["in", "out"] };
            // Only what most of it is, or the line would jump around.
            let sign = if going > coming { signs[1] } else { signs[0] };
            let detail = if coming + going < 1000.0 { "" } else { sign };
            gauge.show(coming + going, &words::rate(coming + going), detail);
        }
    }
}
