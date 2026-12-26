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
    words::{NONE, degrees, percent, waiting},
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

/// Less than this in a second is nothing.
const LEAST: f64 = 1e3;

type Fact = (String, String, bool);

/// What makes disks and networks different here.
struct Kind {
    title: &'static str,
    more: &'static str,
    ways: [&'static str; 2],
    /// Less than this in a second is only what every computer does all the time.
    idle: f64,
    /// At this speed all blocks are filled. What is slower still gets a good part of them.
    most: f64,
    courses: fn(&Record) -> &[Course; 2],
    facts: fn(&Moment) -> Vec<Fact>,
}

const DISKS: Kind = Kind {
    title: "Disk",
    more: "Show more about the disks (5)",
    ways: ["read", "write"],
    idle: 3e6,
    most: DISK,
    courses: |record| &record.disks,
    facts: disks,
};

const NETWORK: Kind = Kind {
    title: "Net",
    more: "Show more about the network (6)",
    ways: ["down", "up"],
    idle: 5e5,
    most: 3.1e8,
    courses: |record| &record.networks,
    facts: networks,
};

impl Kind {
    /// Both directions together, in the line of the title.
    fn figure(&self, record: &Record, is_large: bool) -> Figure {
        let [one, other] = (self.courses)(record);
        let (now, is_quiet) = match one.now().zip(other.now()) {
            None => ("…".into(), true),
            Some((one, other)) if one + other < if is_large { LEAST } else { self.idle } => {
                ("idle".into(), true)
            }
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
        let device = Device::new(kind.title, kind.more, turn);
        let (rows, courses, more) = (column(0.0), column(8.0), Captions::new());
        rows.set_vexpand(true);
        rows.set_valign(gtk::Align::Center);
        let [first, second] = kind.ways;
        // Both courses go back equally far, so one of them says it for both.
        let ways = [(first, false), (second, true)].map(|(name, has_foot)| {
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
            let columns = Columns::new(|palette| palette.primary, has_foot);
            let (caption, course) = (Caption::new(name), device.picture(columns, 40.0));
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
        let figure = self.kind.figure(record, self.device.is_large());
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
            let is_idle = is_idle || now < LEAST;
            set_text(&way.number, &if is_idle { NONE.into() } else { rate(now) });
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
        let widget = line(style::GAP);
        widget.add_css_class("devices");
        widget.set_homogeneous(true);
        let mut turns = turns.into_iter();
        let cells = [DISKS, NETWORK].map(|kind| {
            let (inside, name, now) =
                (line(8.0), label(kind.title, &["section"]), label("", &["figure-now"]));
            now.set_ellipsize(gtk::pango::EllipsizeMode::None);
            inside.append(&name);
            inside.append(&now);
            let button = gtk::Button::builder().child(&inside).build();
            describe(&button, kind.more);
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
            let figure = kind.figure(record, false);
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

/// What something is and how it does, and below that how much went through it.
fn both(name: &str, words: impl IntoIterator<Item = Option<String>>, total: String) -> [Fact; 2] {
    let words = words.into_iter().flatten().filter(|word| !word.is_empty()).collect::<Vec<_>>().join(", ");
    [(name.into(), words, false), ("since startup".into(), total, false)]
}

fn disks(moment: &Moment) -> Vec<Fact> {
    let all = moment.disks.iter().zip(&moment.about.disks).enumerate();
    let rows = |(at, (disk, about)): (usize, (&Disk, &AboutDisk))| {
        let heat = moment.disk_heat.get(at).copied().flatten().map(degrees);
        let name = if about.model.is_empty() { &disk.name } else { &about.model };
        let total = format!("{} read, {} written", size(disk.total.0), size(disk.total.1));
        both(name, [Some(format!("{} busy", percent(disk.busy))), heat], total)
    };
    all.flat_map(rows).chain(waiting(moment.pressure.disks)).collect()
}

fn networks(moment: &Moment) -> Vec<Fact> {
    let mut all: Vec<(&Network, &AboutNetwork)> =
        moment.networks.iter().zip(&moment.about.networks).collect();
    // The one that is in use comes first.
    all.sort_by_key(|(one, _)| Some(&one.name) != moment.main_network.as_ref());
    let rows = |(one, about): (&Network, &AboutNetwork)| {
        let speed = about.speed.map(|bits| format!("{} Gb/s", bits / 1e9));
        let kind = if about.is_wireless { Some("wireless".to_string()) } else { speed };
        let bad = one.lost + one.broken;
        let lost = (bad > 0).then(|| format!("{} lost", count(bad as usize, "packet")));
        both(&one.name, [kind, lost], format!("{} down, {} up", size(one.total.0), size(one.total.1)))
    };
    all.into_iter().flat_map(rows).collect()
}
