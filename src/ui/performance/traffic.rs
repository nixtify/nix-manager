//! The panes of the disks and of the network: two rows that say nothing until something happens. Large, both directions
//! have a course, and every single disk or network a line. Where there is no room, both together are one flat row.

use std::rc::Rc;

use gtk::prelude::*;

use super::{
    blocks::Meter,
    columns::{Columns, Scale, round_up},
    device::{Caption, Captions, Device, Figure},
    picture::Picture,
    record::{Course, Record},
    words::{degrees, percent, waiting},
};
use crate::{
    engine::{
        performance::Moment,
        traffic::{AboutDisk, AboutNetwork, Disk, Network},
    },
    ui::{
        style,
        widgets::{column, describe, label, line, set_class, set_text},
        words::{count, rate, size},
    },
};

/// How much a good disk reads in a second.
pub const DISK: f64 = 2.6e9;

type Fact = (String, String, bool);

/// What makes disks and networks different here.
struct Kind {
    title: &'static str,
    what: &'static str,
    ways: [&'static str; 2],
    /// Less than this in a second is only what every computer does all the time.
    idle: f64,
    /// At this speed all blocks are filled. What is slower still gets a good part of them.
    most: f64,
    courses: fn(&Record) -> &[Course; 2],
    facts: fn(&Moment) -> Vec<Fact>,
}

const DISKS: Kind = Kind {
    title: "disk",
    what: "the disks",
    ways: ["read", "write"],
    idle: 3e6,
    most: DISK,
    courses: |record| &record.disks,
    facts: disks,
};

const NETWORK: Kind = Kind {
    title: "net",
    what: "the network",
    ways: ["down", "up"],
    idle: 5e5,
    most: 3.1e8,
    courses: |record| &record.networks,
    facts: networks,
};

impl Kind {
    /// Both directions together, in the line of the title.
    fn figure(&self, record: &Record) -> Figure {
        let [one, other] = (self.courses)(record);
        let (now, is_quiet) = match one.now().zip(other.now()) {
            None => ("…".into(), true),
            Some((one, other)) if one + other < self.idle => ("idle".into(), true),
            Some((one, other)) => (rate(one + other), false),
        };
        Figure { now, is_quiet, ..Figure::default() }
    }
}

struct Way {
    row: gtk::Box,
    meter: Rc<Picture<Meter>>,
    number: gtk::Label,
    caption: Caption,
    course: Rc<Picture<Columns>>,
}

pub struct Traffic {
    pub device: Rc<Device>,
    kind: Kind,
    ways: [Way; 2],
    more: Captions,
}

impl Traffic {
    pub fn disks(turn: impl Fn() + Clone + 'static) -> Self {
        Self::new(DISKS, turn)
    }

    pub fn network(turn: impl Fn() + Clone + 'static) -> Self {
        Self::new(NETWORK, turn)
    }

    fn new(kind: Kind, turn: impl Fn() + Clone + 'static) -> Self {
        let device = Device::new(kind.title, kind.what, turn);
        let (rows, courses, more) = (column(0.0), column(8.0), Captions::new());
        rows.set_vexpand(true);
        rows.set_valign(gtk::Align::Center);
        let ways = kind.ways.map(|name| {
            let row = line(10.0);
            row.set_css_classes(&["captioned", "low"]);
            let title = label(name, &["quiet"]);
            title.set_width_chars(5);
            let meter = Picture::new(Meter::new(None), 12.0, |_| {});
            meter.area.set_valign(gtk::Align::Center);
            let number = label("", &["number"]);
            // Its place is always as wide as the longest number, so that the blocks stay where they are.
            number.set_width_chars(8);
            number.set_xalign(1.0);
            row.append(&title);
            row.append(&meter.area);
            row.append(&number);
            rows.append(&row);
            let (caption, course) =
                (Caption::new(name), device.picture(Columns::new(|palette| palette.primary, false), 40.0));
            course.area.set_vexpand(true);
            courses.append(&caption.widget);
            courses.append(&course.area);
            Way { row, meter, number, caption, course }
        });
        courses.append(&more.widget);
        device.fill(&rows);
        device.fill(&courses);
        device.add(&rows, false);
        device.add(&courses, true);
        device.follow(&ways[0].meter, |_| {});
        Self { device, kind, ways, more }
    }

    pub fn show(&self, record: &Record) {
        let Some(moment) = &record.moment else { return };
        let figure = self.kind.figure(record);
        let is_idle = figure.is_quiet;
        self.device.set(figure);
        for ((way, name), course) in self.ways.iter().zip(self.kind.ways).zip((self.kind.courses)(record)) {
            let now = course.now().unwrap_or(0.0);
            if self.device.is_large() {
                way.caption.set(name, &rate(now), false);
                way.course
                    .set(course, Scale { top: round_up(course.highest().max(1e6)), words: rate, hot: None });
                way.course.refresh();
                continue;
            }
            let part = if is_idle { 0.0 } else { (now / self.kind.most).sqrt() };
            if way.meter.set(part, 0.75) {
                way.meter.refresh();
            }
            set_text(&way.number, &if is_idle { String::new() } else { rate(now) });
            set_class(&way.row, "idle", is_idle);
        }
        if self.device.is_large() {
            self.more.set(&(self.kind.facts)(moment));
        }
    }
}

/// Disks and network in one flat row, which leaves the room to the list of programs. A click makes one of them large.
pub struct Strip {
    pub widget: gtk::Box,
    cells: [(Kind, gtk::Button, gtk::Label); 2],
}

impl Strip {
    pub fn new(turns: [impl Fn() + 'static; 2]) -> Self {
        let widget = line(style::GAP as f32);
        widget.add_css_class("strip");
        widget.set_homogeneous(true);
        let mut turns = turns.into_iter();
        let cells = [DISKS, NETWORK].map(|kind| {
            let (inside, name, now) =
                (line(8.0), label(kind.title, &["section"]), label("", &["figure-now"]));
            name.set_hexpand(true);
            now.set_ellipsize(gtk::pango::EllipsizeMode::None);
            inside.append(&name);
            inside.append(&now);
            let button = gtk::Button::builder().child(&inside).build();
            describe(&button, &format!("Show more about {}", kind.what));
            if let Some(turn) = turns.next() {
                button.connect_clicked(move |_| turn());
            }
            widget.append(&button);
            (kind, button, now)
        });
        Self { widget, cells }
    }

    pub fn show(&self, record: &Record) {
        for (kind, _, now) in &self.cells {
            let figure = kind.figure(record);
            set_text(now, &figure.now);
            set_class(now, "idle", figure.is_quiet);
        }
    }

    /// What is large has a pane of its own.
    pub fn set_large(&self, is_large: [bool; 2]) {
        for ((_, button, _), is_large) in self.cells.iter().zip(is_large) {
            button.set_visible(!is_large);
        }
    }
}

fn join(words: impl IntoIterator<Item = Option<String>>) -> String {
    words.into_iter().flatten().filter(|word| !word.is_empty()).collect::<Vec<_>>().join(", ")
}

fn disks(moment: &Moment) -> Vec<Fact> {
    let all = moment.disks.iter().zip(&moment.about.disks).enumerate();
    let row = |(at, (disk, about)): (usize, (&Disk, &AboutDisk))| {
        let heat = moment.disk_heat.get(at).copied().flatten().map(degrees);
        let work = Some(format!("busy {}", percent(disk.busy)));
        let total =
            Some(format!("{} read, {} written since the start", size(disk.total.0), size(disk.total.1)));
        let name = if about.model.is_empty() { &disk.name } else { &about.model };
        (name.clone(), join([work, heat, total]), false)
    };
    all.map(row).chain(waiting(moment.pressure.disks)).collect()
}

fn networks(moment: &Moment) -> Vec<Fact> {
    let row = |(one, about): (&Network, &AboutNetwork)| {
        let speed = about.speed.map(|bits| format!("{} Gb/s", bits / 1e9));
        let kind = if about.is_wireless { Some("wireless".to_string()) } else { speed };
        let total = Some(format!("{} down, {} up since the start", size(one.total.0), size(one.total.1)));
        let bad = one.lost + one.broken;
        let lost = (bad > 0).then(|| format!("{} lost", count(bad as usize, "packet")));
        (one.name.clone(), join([kind, total, lost]), false)
    };
    let mut rows: Vec<Fact> = moment.networks.iter().zip(&moment.about.networks).map(row).collect();
    // The one that is in use comes first.
    if let Some(at) = rows.iter().position(|row| Some(&row.0) == moment.main_network.as_ref()) {
        rows[..=at].rotate_right(1);
    }
    rows
}
