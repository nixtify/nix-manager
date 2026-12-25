//! The panes of the graphics card and of its memory. A laptop can have two cards: the one that works is drawn, and the
//! other one has a line. A card that sleeps is never woken up, not even to ask it something.

use std::rc::Rc;

use gtk::prelude::*;

use super::{
    blocks::{Cells, Full},
    columns::{Columns, Scale},
    device::{Caption, Captions, Device, Figure},
    picture::Picture,
    record::Record,
    words::{degrees, hot, megahertz, percent, watts, whole_bytes},
};
use crate::{
    engine::{
        gpu::{About, Details, Fan},
        performance::Graphics,
    },
    ui::{
        widgets::{column, line, paragraph, set_text},
        words::{memory, memory_of, thousands},
    },
};

const ASLEEP: &str = "It uses no power, and wakes up when a program needs it.";

pub struct Card {
    pub device: Rc<Device>,
    course: Rc<Picture<Columns>>,
    /// Power and heat, each with its number.
    sides: [(gtk::Box, Caption, Rc<Picture<Columns>>); 2],
    more: Captions,
    about: gtk::Label,
    others: Captions,
}

impl Card {
    pub fn new(turn: impl Fn() + Clone + 'static) -> Self {
        let device = Device::new("gpu", "the graphics card", turn);
        let course = device.picture(Columns::new(|palette| palette.primary, true), 40.0);
        course.area.set_vexpand(true);
        let whole = column(8.0);
        whole.append(&course.area);
        let both = line(24.0);
        both.set_homogeneous(true);
        let sides = ["power", "hot spot"].map(|name| {
            let (side, caption) = (column(4.0), Caption::new(name));
            let picture = device.picture(Columns::new(|palette| palette.secondary, false), 56.0);
            side.append(&caption.widget);
            side.append(&picture.area);
            both.append(&side);
            (side, caption, picture)
        });
        let (more, about, others) = (Captions::new(), paragraph("", &["quiet"]), Captions::new());
        for part in [both.upcast_ref::<gtk::Widget>(), more.widget.upcast_ref(), about.upcast_ref()] {
            whole.append(part);
            device.add(part, true);
        }
        whole.append(&others.widget);
        device.pane.add_row(&whole);
        device.follow(&course, |_| {});
        Self { device, course, sides, more, about, others }
    }

    pub fn show(&self, record: &Record, is_bright: bool) {
        let Some(moment) = &record.moment else { return };
        let (Some(now), Some(about), Some(course)) =
            (moment.graphics.first(), moment.about.cards.first(), record.cards.first())
        else {
            return;
        };
        self.device.set(figure(now, about, course.busy.now()));
        self.course.set(&course.busy, Scale::percent(), is_bright);
        self.course.refresh();
        let others = moment.graphics.iter().zip(&moment.about.cards).skip(1);
        self.others
            .set(&others.map(|(now, about)| (about.name.clone(), busy(now), false)).collect::<Vec<_>>());
        if !self.device.is_large() {
            return;
        }
        let details = &now.details;
        let limit = about.limits.hot_spot.or(about.limits.edge);
        let heat = details.hot_spot.or(now.load.and_then(|load| load.temperature));
        let is_hot = heat.is_some_and(|heat| heat >= hot(limit));
        let top = |limit: Option<f64>, most: f64| limit.unwrap_or(most);
        let sides = [
            ("power", details.power, watts as fn(f64) -> String, &course.power, false),
            (
                if details.hot_spot.is_some() { "hot spot" } else { "temperature" },
                heat,
                degrees,
                &course.heat,
                is_hot,
            ),
        ];
        let tops = [top(details.power_limit, course.power.highest(usize::MAX).max(10.0)), top(limit, 100.0)];
        for (((side, caption, picture), (name, value, words, course, is_hot)), top) in
            self.sides.iter().zip(sides).zip(tops)
        {
            side.set_visible(value.is_some());
            let Some(value) = value else { continue };
            caption.set(name, &words(value), is_hot);
            let hot = (name != "power").then(|| hot(limit));
            picture.set(course, Scale { top, words, hot }, is_bright);
            picture.refresh();
        }
        self.more.set(&facts(now));
        set_text(&self.about, &sentence(now, about));
    }
}

/// "35 %", or what else there is to say about how busy it is.
fn busy(now: &Graphics) -> String {
    match now.load {
        Some(load) if load.sleeps => "asleep".into(),
        load => percent(load.map_or(now.own, |load| load.busy)),
    }
}

fn figure(now: &Graphics, about: &About, busy: Option<f64>) -> Figure {
    if now.load.is_some_and(|load| load.sleeps) {
        return Figure { now: "asleep".into(), is_quiet: true, ..Figure::default() };
    }
    let heat = now.load.and_then(|load| load.temperature);
    let heat = heat.map(|heat| (degrees(heat), heat >= hot(about.limits.edge)));
    let text = busy.map_or("…".into(), percent);
    Figure { heat, short: text.clone(), now: text, is_quiet: false }
}

/// What only matters sometimes has a line of its own when it does.
fn facts(now: &Graphics) -> Vec<(String, String, bool)> {
    let details = &now.details;
    let video =
        details.video.filter(|video| *video > 0.005).map(|video| ("video".into(), percent(video), false));
    let is_slowed = details.held.is_some_and(|held| held.by_heat);
    video.into_iter().chain(is_slowed.then(|| ("slowed down by".into(), "heat".into(), true))).collect()
}

/// "2,386 MHz, fan at 1,406 rpm, up to 263 W, PCIe 4 with 16 lanes"
fn sentence(now: &Graphics, about: &About) -> String {
    let Details { clock, fan, power_limit, link, slept, worked, .. } = &now.details;
    if now.load.is_some_and(|load| load.sleeps) {
        let share = slept.zip(*worked).map(|(slept, worked)| {
            let part = slept.as_secs_f64() / (slept + worked).as_secs_f64().max(1.0);
            format!(" It has slept {} of the time since the computer started.", percent(part))
        });
        return format!("{ASLEEP}{}", share.unwrap_or_default());
    }
    let clock = clock.map(|now| match about.limits.clock {
        Some(most) => format!("{} of {}", thousands((now / 1e6).round() as usize), megahertz(most)),
        None => megahertz(now),
    });
    let fan = fan.map(|fan| match fan {
        Fan::Turns(turns) if turns < 1.0 => "fan stands still".into(),
        Fan::Turns(turns) => format!("fan at {} rpm", thousands(turns.round() as usize)),
        Fan::Part(part) => format!("fan at {}", percent(part)),
    });
    let facts = [
        clock,
        fan,
        power_limit.map(|limit| format!("up to {}", watts(limit))),
        link.map(|link| format!("PCIe {} with {} lanes", link.generation, link.lanes)),
        now.load.is_none().then(|| "only your own programs can be measured".into()),
    ];
    facts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// The memory of the card.
pub struct Video {
    pub device: Rc<Device>,
    cells: Rc<Picture<Cells>>,
    course: Rc<Picture<Columns>>,
    about: gtk::Label,
}

impl Video {
    pub fn new(turn: impl Fn() + Clone + 'static) -> Self {
        let device = Device::new("vram", "the memory of the graphics card", turn);
        let cells = device.picture(Cells::default(), 12.0);
        let course = device.picture(Columns::new(|palette| palette.primary, true), 60.0);
        let about = paragraph("", &["quiet"]);
        let whole = memory_box(&device, &course, &cells, &about, &[]);
        device.pane.add_row(&whole);
        device.follow(&cells, |_| {});
        Self { device, cells, course, about }
    }

    /// `own` is the program that the page is about, and whether somebody has chosen it.
    pub fn show(&self, record: &Record, own: Option<(String, u64)>, is_chosen: bool, is_bright: bool) {
        let Some(moment) = &record.moment else { return };
        let (Some(now), Some(about), Some(course)) =
            (moment.graphics.first(), moment.about.cards.first(), record.cards.first())
        else {
            return;
        };
        let sleeps = now.load.is_some_and(|load| load.sleeps);
        let (used, all) = now.load.map(|load| load.memory).unwrap_or_default();
        let all = all.max(about.memory);
        self.device.set(match () {
            () if sleeps => Figure { now: "asleep".into(), is_quiet: true, ..Figure::default() },
            () if all == 0 => Figure { now: "shared".into(), is_quiet: true, ..Figure::default() },
            () => Figure {
                now: memory_of(used, all),
                short: percent(used as f64 / all as f64),
                ..Figure::default()
            },
        });
        self.cells.set(Full { all, used, cache: 0, own, is_chosen });
        self.cells.refresh();
        if self.device.is_large() {
            self.course.set(
                &course.memory,
                Scale { top: all.max(1) as f64, words: whole_bytes, hot: None },
                is_bright,
            );
            self.course.refresh();
            set_text(&self.about, &video(now, about, all));
        }
    }
}

/// "16 GiB by Samsung, at 2,487 MHz, 62 °C, busy 12 %"
fn video(now: &Graphics, about: &About, all: u64) -> String {
    let details = &now.details;
    let size = (all > 0).then(|| match &about.memory_maker {
        Some(maker) => format!("{} by {maker}", whole_bytes(all as f64)),
        None => whole_bytes(all as f64),
    });
    let facts = [
        size,
        details.memory_clock.map(|clock| format!("at {}", megahertz(clock))),
        details.memory_heat.map(degrees),
        details.memory_busy.map(|busy| format!("busy {}", percent(busy))),
        details
            .borrowed
            .filter(|bytes| *bytes > 0)
            .map(|borrowed| format!("{} borrowed from the ram", memory(borrowed))),
    ];
    facts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// How a pane for a memory is built: how it went, how full it is now, and what else there is to know.
pub fn memory_box(
    device: &Device,
    course: &Picture<Columns>,
    cells: &Picture<Cells>,
    about: &gtk::Label,
    more: &[&gtk::Widget],
) -> gtk::Box {
    let whole = column(12.0);
    course.area.set_vexpand(true);
    cells.area.set_vexpand(true);
    whole.append(&course.area);
    whole.append(&cells.area);
    device.add(&course.area, true);
    for part in more.iter().copied().chain([about.upcast_ref()]) {
        whole.append(part);
        device.add(part, true);
    }
    whole
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::engine::gpu::{Held, Limits, Link, Load, Vendor};

    fn card(sleeps: bool) -> Graphics {
        let load = Load { busy: 0.93, memory: (8 << 30, 16 << 30), temperature: Some(61.0), sleeps };
        Graphics { load: Some(load), ..Graphics::default() }
    }

    fn about() -> About {
        let (name, memory_maker) = (String::new(), None);
        About { name, vendor: Vendor::Amd, memory: 0, memory_maker, limits: Limits::default() }
    }

    #[test]
    fn a_card_is_described_in_one_line() {
        let mut now = card(false);
        now.details.clock = Some(2.386e9);
        now.details.fan = Some(Fan::Turns(1406.0));
        now.details.power_limit = Some(263.0);
        now.details.link = Some(Link { generation: 4, lanes: 16 });
        assert_eq!(
            sentence(&now, &about()),
            "2,386 MHz, fan at 1,406 rpm, up to 263 W, PCIe 4 with 16 lanes"
        );
        let known = About { limits: Limits { clock: Some(2.565e9), ..Limits::default() }, ..about() };
        assert!(sentence(&now, &known).starts_with("2,386 of 2,565 MHz, "));
        assert_eq!(sentence(&card(false), &about()), "");
    }

    #[test]
    fn a_card_that_sleeps_says_so_and_nothing_else() {
        let mut now = card(true);
        assert_eq!((busy(&now), figure(&now, &about(), Some(0.0)).now), ("asleep".into(), "asleep".into()));
        (now.details.slept, now.details.worked) =
            (Some(Duration::from_secs(90)), Some(Duration::from_secs(10)));
        assert!(
            sentence(&now, &about()).ends_with("It has slept 90 % of the time since the computer started.")
        );
    }

    #[test]
    fn only_heat_is_worth_a_warning() {
        let mut now = card(false);
        now.details.held = Some(Held { by_power: true, by_current: false, by_heat: false });
        assert_eq!(facts(&now), []);
        now.details.held = Some(Held { by_power: true, by_current: false, by_heat: true });
        assert_eq!(facts(&now), [("slowed down by".to_string(), "heat".to_string(), true)]);
        // Being busy is what it is there for.
        assert!(!figure(&now, &about(), Some(1.0)).heat.unwrap().1);
    }
}
