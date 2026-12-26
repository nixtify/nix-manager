//! The live numbers of the computer: processor, memory, graphics card and disk. In the console they are graphs in frames
//! of their own, in the open style slim bars. They only look at the computer while somebody can see them.
//!
//! Load is what a computer is for, so none of them gives alarm when it is high. Only heat does.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    time::Duration,
};

use gtk::{cairo, glib, prelude::*};

use super::{
    drawings::{Blocks, paint, rounded},
    look,
    mosaic::Air,
    motion::{self, Spring},
    narrow,
    widgets::{card, column, label, line, px, pxf, set_class, set_text, titled},
    words,
};
use crate::{
    config::Style,
    engine::{
        gpu::Card,
        heat::hot,
        storage,
        vitals::{Vitals, Watch},
    },
    theme::{Color, Palette},
};

type Paint = fn(&Palette) -> Color;

const EVERY: Duration = Duration::from_secs(1);
/// Two looks shortly after each other, so that the first numbers do not take a second.
const FIRST: Duration = Duration::from_millis(300);
/// More columns than this fit on no monitor.
const KEPT: usize = 240;
/// Smaller differences than this are less than a pixel or two, and nobody sees them move.
const SEEN: f64 = 0.02;
/// A column with its gap, and the gap.
const COLUMN: (f32, f32) = (10.0, 3.0);
/// The least height of a bar, and the one with several rows of blocks that it takes where there is room.
const BAR: (f32, f32) = (12.0, 60.0);

/// What it shows, and how it gets there.
#[derive(Default)]
struct State {
    /// Parts of 1, the newest last.
    values: RefCell<VecDeque<f64>>,
    /// The newest one, which goes on from where the last one was.
    newest: Spring,
    moves: Cell<bool>,
}

impl State {
    fn last(&self) -> f64 {
        self.values.borrow().back().copied().unwrap_or(0.0)
    }

    fn push(self: &Rc<Self>, value: f64, area: &gtk::DrawingArea, show: impl Fn(&Self) + 'static) {
        {
            let mut values = self.values.borrow_mut();
            values.push_back(value);
            if values.len() > KEPT {
                values.pop_front();
            }
        }
        let is_still = !self.moves.get() && (value - self.newest.at()).abs() < SEEN;
        if is_still || !look().animations {
            self.newest.jump(value);
            show(self);
        } else if !self.moves.replace(true) {
            let state = Rc::downgrade(self);
            motion::run(area, move |_, seconds| {
                let Some(state) = state.upgrade() else { return false };
                let value = state.last();
                let moves = state.newest.step(value, seconds, 240.0, 0.15)
                    && !state.newest.is_near(value, SEEN / 2.0);
                if !moves {
                    state.newest.jump(value);
                }
                show(&state);
                state.moves.set(moves);
                moves
            });
        }
    }
}

/// How something went over the last minute, one column for every second.
fn graph(state: &Rc<State>, color: Paint) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().hexpand(true).vexpand(true).content_height(px(44.0)).build();
    // The number in the title says the same in words.
    area.set_accessible_role(gtk::AccessibleRole::Presentation);
    let shown = Rc::clone(state);
    area.set_draw_func(move |_, context, width, height| {
        columns(context, (f64::from(width), f64::from(height)), &shown, color);
    });
    area
}

fn columns(context: &cairo::Context, (width, height): (f64, f64), state: &State, color: Paint) {
    let look = look();
    let palette = &look.palette;
    let gap = f64::from(pxf(COLUMN.1)).round();
    let count = ((width + gap) / f64::from(pxf(COLUMN.0))).floor().max(1.0) as usize;
    let step = (width + gap) / count as f64;
    // What is above the edge is for columns that swing over it.
    let top = height * 0.08;
    let least = f64::from(pxf(3.0)).round();
    let values = state.values.borrow();
    for back in 0..count {
        // From the right to the left, so the oldest ones fall out.
        let value = values.iter().rev().nth(back).copied();
        let value = if back == 0 { value.map(|_| state.newest.at()) } else { value };
        let tall = value.map_or(0.0, |value| value * (height - top)).clamp(least, height);
        let (start, end) =
            ((width + gap - (back + 1) as f64 * step).round(), (width + gap - back as f64 * step).round());
        rounded(context, (start, height - tall, end - start - gap, tall), f64::from(pxf(2.0) * look.corners));
        let main = color(palette);
        // Older columns fade, and the ground is always there, so that silence is a line and not a hole.
        let fresh = 1.0 - 0.7 * (back as f32 / count as f32);
        let shade =
            if value.is_some() { palette.surface_highest.mix(main, fresh) } else { palette.surface_highest };
        paint(context, shade, 1.0);
        let _ = context.fill();
    }
}

/// One number of the computer in the style of the window.
struct Gauge {
    widget: gtk::Widget,
    /// The one temperature that matters, and the value of now.
    heat: gtk::Label,
    figure: gtk::Label,
    state: Rc<State>,
    area: gtk::DrawingArea,
    /// Only where it is a bar.
    blocks: Option<Rc<Blocks>>,
}

impl Gauge {
    /// `more` stands below a bar, where there is room for it.
    fn new(name: &str, color: Paint, is_graph: bool, more: Option<&gtk::Box>) -> Self {
        let is_console = look().style == Style::Console;
        let state = Rc::new(State::default());
        let numbers = line(16.0);
        let [heat, figure] = std::array::from_fn(|_| {
            let number = label("", &["caption", if is_console { "mono" } else { "version" }]);
            number.set_ellipsize(gtk::pango::EllipsizeMode::None);
            numbers.append(&number);
            number
        });
        heat.set_visible(false);
        let blocks = (!is_graph || !is_console).then(|| Rc::new(Blocks::new(BAR.0)));
        if let Some(blocks) = &blocks {
            blocks.tint(color);
            blocks.area.update_property(&[gtk::accessible::Property::Label(name)]);
        }
        let area = blocks.as_ref().map_or_else(|| graph(&state, color), |blocks| blocks.area.clone());
        let widget = if is_console {
            let card = card(10.0);
            let picture = line(0.0);
            picture.set_vexpand(true);
            picture.append(&area);
            if !is_graph {
                picture.append(&Air::new(BAR));
            }
            card.append(&picture);
            if let Some(more) = more {
                card.append(more);
            }
            titled(name, Some(numbers.upcast_ref()), &card)
        } else {
            let whole = column(8.0);
            let head = line(8.0);
            let title = label(name, &["key"]);
            title.set_hexpand(true);
            head.append(&title);
            head.append(&numbers);
            whole.append(&head);
            whole.append(&area);
            whole.set_margin_bottom(px(6.0));
            whole.upcast()
        };
        // In the console, a taller window is more picture.
        widget.set_vexpand(is_console && is_graph);
        widget.set_widget_name(&name.to_lowercase());
        Self { widget, heat, figure, state, area, blocks }
    }

    fn show_heat(&self, degrees: Option<f64>, limit: Option<f64>) {
        self.heat.set_visible(degrees.is_some());
        set_text(&self.heat, &degrees.map(|degrees| format!("{degrees:.0} °C")).unwrap_or_default());
        set_class(&self.heat, "bad", degrees.is_some_and(|degrees| degrees >= hot(limit)));
    }

    fn show(&self, value: f64, figure: &str) {
        set_text(&self.figure, figure);
        let (area, blocks) = (self.area.clone(), self.blocks.clone());
        self.state.push(value, &self.area, move |state| match &blocks {
            Some(blocks) => blocks.show(state.newest.at().clamp(0.0, 1.0)),
            None => area.queue_draw(),
        });
    }
}

/// Processor, memory, graphics card and disk, for as long as somebody can see them.
pub struct Live {
    processor: Gauge,
    memory: Gauge,
    /// The graphics card and its memory, if it can be asked.
    graphics: Option<[Gauge; 2]>,
    disk: Gauge,
    /// What the disk is doing.
    traffic: [gtk::Label; 2],
    /// Grows whenever the widgets come or go, so that an older watch notices that it is no longer wanted.
    turn: Cell<u32>,
}

impl Live {
    pub fn new() -> Rc<Self> {
        let traffic = [label("", &["mono", "quiet"]), label("", &["mono", "quiet"])];
        traffic[0].set_hexpand(true);
        let below = line(12.0);
        traffic.iter().for_each(|one| below.append(one));
        let live = Rc::new(Self {
            processor: Gauge::new("CPU", |palette| palette.primary, true, None),
            memory: Gauge::new("RAM", |palette| palette.secondary, true, None),
            graphics: Card::find().map(|_| {
                [
                    Gauge::new("GPU", |palette| palette.primary, true, None),
                    Gauge::new("VRAM", |palette| palette.secondary, true, None),
                ]
            }),
            disk: Gauge::new("Disk", |palette| palette.secondary, false, Some(&below)),
            traffic,
            turn: Cell::default(),
        });
        // All of them come and go together, so one is enough to ask.
        let shown = Rc::downgrade(&live);
        live.processor.widget.connect_map(move |_| {
            if let Some(live) = shown.upgrade() {
                live.turn.set(live.turn.get() + 1);
                live.watch();
            }
        });
        let hidden = Rc::downgrade(&live);
        live.processor.widget.connect_unmap(move |_| {
            if let Some(live) = hidden.upgrade() {
                live.turn.set(live.turn.get() + 1);
            }
        });
        live
    }

    /// Each with its letter in the map of the page.
    pub fn widgets(&self) -> Vec<(char, &gtk::Widget)> {
        let mut all = vec![('c', &self.processor.widget), ('m', &self.memory.widget)];
        if let Some([load, memory]) = &self.graphics {
            all.extend([('x', &load.widget), ('v', &memory.widget)]);
        }
        all.push(('d', &self.disk.widget));
        all
    }

    pub fn has_graphics(&self) -> bool {
        self.graphics.is_some()
    }

    /// Looks every second, until somebody closes the page. This has a thread of its own that sleeps nearly all the
    /// time, so nothing else in the program can hold it up, and a slow sensor holds up nothing else.
    fn watch(self: &Rc<Self>) {
        let (sender, receiver) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let mut watch = Watch::default();
            let mut time = FIRST;
            watch.look(time);
            loop {
                let seen = (watch.look(time), storage::disk());
                if sender.send_blocking(seen).is_err() {
                    return;
                }
                time = EVERY;
            }
        });
        let (turn, live) = (self.turn.get(), Rc::downgrade(self));
        glib::spawn_future_local(async move {
            while let Ok((vitals, disk)) = receiver.recv().await {
                // The thread ends when nobody receives anything.
                let Some(live) = live.upgrade().filter(|live| live.turn.get() == turn) else { return };
                if let Some(vitals) = vitals {
                    live.show(&vitals);
                }
                if let Some(disk) = disk.filter(|disk| disk.size > 0) {
                    let used = disk.size - disk.left.min(disk.size);
                    live.disk
                        .show(used as f64 / disk.size as f64, &words::part_of(used, disk.size, words::size));
                }
            }
        });
    }

    fn show(&self, vitals: &Vitals) {
        let percent = |part: f64| format!("{:.0} %", part * 100.0);
        let memory = |gauge: &Gauge, (used, all): (u64, u64)| {
            let text = words::memory_of(used, all);
            // Everybody knows what memory is counted in, and beside the title there is no room for more.
            let text = text.rsplit_once(' ').filter(|_| narrow()).map_or(&*text, |(numbers, _)| numbers);
            gauge.show(used as f64 / all.max(1) as f64, text);
        };
        self.processor.show_heat(vitals.temperature, vitals.limit);
        self.processor.show(vitals.processor, &percent(vitals.processor));
        memory(&self.memory, vitals.memory);
        if let (Some([load, own]), Some(seen)) = (&self.graphics, vitals.graphics) {
            load.show_heat(seen.temperature.filter(|_| !seen.sleeps), vitals.graphics_limit);
            if seen.sleeps {
                // Laptops switch the large card off while nobody needs it.
                load.show(0.0, "asleep");
                own.show(0.0, "asleep");
            } else {
                load.show(seen.busy, &percent(seen.busy));
                memory(own, seen.memory);
            }
        }
        set_text(&self.traffic[0], &format!("read {}", words::rate(vitals.read)));
        set_text(&self.traffic[1], &format!("write {}", words::rate(vitals.written)));
    }
}
