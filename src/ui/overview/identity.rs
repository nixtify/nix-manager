//! Who this is: the logo and the facts about the computer, as programs like fastfetch show them.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk::{Align, accessible, pango, prelude::*};

use super::{
    super::{
        App,
        data::Data,
        drawings::{paint, rounded},
        logo::{Logo, Mode, decoded},
        look,
        mosaic::{Air, Mosaic, Plan},
        motion, narrow,
        widgets::{
            card, column, label, line, px, pxf, separator, set_class, set_text, titled, whole_on_hover,
        },
        words,
    },
    module::{data, is_console},
};
use crate::{
    engine::facts::{self, Facts},
    theme::{Color, Palette},
};

/// The logo beside the facts, or above them. Without a frame both stand in the middle of the page.
const FRAMED: [Plan; 7] = [
    Plan { from: 860.0, map: &["lllff"] },
    Plan { from: 690.0, map: &["lf"] },
    Plan { from: 640.0, map: &["llllfffff"] },
    Plan { from: 600.0, map: &["lllffff"] },
    Plan { from: 480.0, map: &["lllfffff"] },
    Plan { from: 340.0, map: &["lllfffff"] },
    Plan { from: 0.0, map: &["l", "f"] },
];
/// Where a frame is taller than wide, both below each other are larger.
const STACKED: Plan = Plan { from: 400.0, map: &["lllllllll", "..fffffff"] };
const CENTERED: [Plan; 4] = [
    Plan { from: 1100.0, map: &["..llllllfffffff."] },
    Plan { from: 520.0, map: &["lf"] },
    Plan { from: 340.0, map: &["lllfffff"] },
    Plan { from: 0.0, map: &["l", "f"] },
];

const FACTS: [&str; 13] = [
    "OS",
    "Host",
    "Kernel",
    "Uptime",
    "Packages",
    "Shell",
    "Desktop",
    "CPU",
    "GPU",
    "GPU",
    "Memory",
    "Disk",
    "Generation",
];
/// What the modules beside the list say as well. A short list leaves it out.
const REPEATED: [&str; 4] = ["Packages", "Memory", "Disk", "Generation"];
/// Most computers have one graphics card, so the line for another one only comes when there is one.
const SECOND_CARD: usize = 9;
/// The least height of a line of the list, and the one it takes where there is room.
const LINE: (f32, f32) = (20.0, 28.0);
/// How long a value takes to be decoded, and how much later the next one begins, in seconds.
const DECODES: (f64, f64) = (0.5, 0.045);

pub struct Identity {
    pub widget: gtk::Widget,
    logo: Logo,
    /// User, the sign between them and the computer, or all of it in one title.
    names: Vec<gtk::Label>,
    /// The version, in the line of the frame.
    release: gtk::Label,
    /// The value of every fact, with everything in its row.
    rows: Vec<(gtk::Label, [gtk::Widget; 3])>,
    list: gtk::Box,
    values: RefCell<Vec<String>>,
    /// Seconds since the values began to appear.
    passed: Cell<f64>,
    arrives: Cell<bool>,
}

impl Identity {
    pub fn new() -> Rc<Self> {
        let logo = Logo::new();
        logo.set_vexpand(true);
        logo.set_has_tooltip(false);
        logo.stay_awake();
        logo.update_property(&[accessible::Property::Label("NixOS")]);
        let list = column(0.0);
        list.set_valign(Align::Center);
        let mut names = Vec::new();
        if !is_console() {
            let name = line(0.0);
            for (text, color) in [("", "accent"), ("@", "quiet"), ("", "second")] {
                let part = label(text, &["title", color]);
                part.set_ellipsize(pango::EllipsizeMode::None);
                name.append(&part);
                names.push(part);
            }
            name.set_margin_bottom(px(10.0));
            list.append(&name);
            let line = separator();
            line.set_margin_bottom(px(10.0));
            list.append(&line);
        }
        let table = gtk::Grid::builder().column_spacing(px(if is_console() { 14.0 } else { 20.0 })).build();
        let rows = FACTS.iter().enumerate().map(|(at, name)| {
            let classes: &[&str] = if is_console() { &["fact", "mono"] } else { &["fact"] };
            let key = label(name, classes);
            let value = label("", if is_console() { &["mono"] } else { &["version"] });
            value.set_hexpand(true);
            // Two lines where there is little room, and never more.
            value.set_wrap(true);
            value.set_wrap_mode(pango::WrapMode::WordChar);
            value.set_lines(2);
            whole_on_hover(&value);
            let air = Air::new(LINE);
            for (column, widget) in [&key, &value].into_iter().enumerate() {
                widget.set_valign(Align::Center);
                table.attach(widget, column as i32, at as i32, 1, 1);
            }
            // It is only as tall as the line, and shares its place with the name.
            table.attach(&air, 0, at as i32, 1, 1);
            (value.clone(), [key.upcast(), value.upcast(), air.upcast()])
        });
        let rows = rows.collect();
        list.append(&table);
        list.append(&swatches());
        let sides = Mosaic::new(if is_console() { &FRAMED } else { &CENTERED }, 28.0);
        sides.set_vexpand(true);
        if is_console() {
            sides.stack(&STACKED, 1.0);
        }
        sides.put('l', &logo);
        sides.put('f', &list);
        let release = data("");
        let widget = if is_console() {
            let card = card(0.0);
            card.append(&sides);
            let whole = titled("", Some(release.upcast_ref()), &card);
            // Who this is becomes known a moment later.
            let head = whole.first_child().and_then(|head| head.first_child());
            names.extend(head.and_downcast::<gtk::Label>());
            whole
        } else {
            sides.upcast()
        };
        // Beside the graphs it grows with them. Alone it would only stand between two gaps.
        widget.set_vexpand(!is_console());
        widget.set_widget_name("identity");
        Rc::new(Self {
            widget,
            logo,
            names,
            release,
            rows,
            list,
            values: RefCell::default(),
            passed: Cell::new(f64::MAX),
            arrives: Cell::default(),
        })
    }

    /// Brings everything in line with the data. What is not known yet stays empty, what nobody can know is left out.
    pub fn update(&self, app: &App, facts: Option<&Facts>) {
        let known = app.data.borrow();
        if let Some(running) = known.running() {
            self.logo.set_text(running.path.trim_start_matches("/nix/store/"));
        }
        self.logo.set_mode(match () {
            () if app.is_working() => Mode::Shining,
            () if app.busy.checking.get() => Mode::Looking,
            () => Mode::Done,
        });
        // Every line has its room before its value is known, or the modules below would have to move.
        let values = facts.filter(|_| known.is_loaded).map(|facts| values(facts, &known, narrow()));
        for (at, (_, row)) in self.rows.iter().enumerate() {
            let is_there = has_line(at, values.as_ref().map(|values| &*values[at]), narrow());
            row.iter().for_each(|widget| widget.set_visible(is_there));
        }
        let is_large = !is_console() && !narrow();
        self.names.iter().for_each(|name| set_class(name, "large", is_large));
        // Where it is the last module, it stands below the others and not in the middle of what is left.
        self.widget.set_valign(if narrow() && !is_console() { Align::Start } else { Align::Fill });
        let (Some(facts), Some(values)) = (facts, values) else { return };
        let whole = format!("{}@{}", facts.user, facts.host);
        match &self.names[..] {
            [user, _, host] => {
                set_text(user, &facts.user);
                set_text(host, &facts.host);
            }
            names => names.iter().for_each(|name| {
                set_text(name, &whole);
            }),
        }
        self.list.update_property(&[accessible::Property::Label(&whole)]);
        set_text(&self.release, &release(&known));
        if self.values.borrow().is_empty() && self.passed.get() < f64::MAX {
            // They arrive only now, although the page has been there for a moment.
            self.passed.set(0.0);
        }
        self.values.replace(values.into());
        self.write();
    }

    /// The logo comes piece by piece, and the values are decoded from the top to the bottom.
    pub fn arrive(self: &Rc<Self>) {
        if !look().animations {
            return;
        }
        self.logo.arrive();
        self.passed.set(0.0);
        self.write();
        if self.arrives.replace(true) {
            return;
        }
        let identity = Rc::downgrade(self);
        motion::run(&self.list, move |_, seconds| {
            let Some(own) = identity.upgrade() else { return false };
            own.passed.set(own.passed.get() + seconds);
            own.write();
            let end = DECODES.0 + DECODES.1 * FACTS.len() as f64;
            let moves = own.values.borrow().is_empty() || own.passed.get() < end;
            own.arrives.set(moves);
            if !moves {
                own.passed.set(f64::MAX);
                own.write();
            }
            moves
        });
    }

    /// Writes the values, as far as they are decoded.
    fn write(&self) {
        for (turn, ((label, _), value)) in self.rows.iter().zip(&*self.values.borrow()).enumerate() {
            let part = (self.passed.get() - turn as f64 * DECODES.1) / DECODES.0;
            if part >= 1.0 {
                set_text(label, value)
            } else {
                set_text(label, &decoded(value, part))
            };
        }
    }
}

fn release(known: &Data) -> String {
    known.running().map(|one| words::release(&one.version)).unwrap_or_default()
}

/// Whether the list has this line. As long as nothing is known, it has those that nearly every computer has.
fn has_line(at: usize, value: Option<&str>, is_short: bool) -> bool {
    let is_likely = value.map_or(at != SECOND_CARD, |value| !value.is_empty());
    is_likely && !(is_short && REPEATED.contains(&FACTS[at]))
}

/// One value for each of `FACTS`, or nothing where nobody can know it.
fn values(facts: &Facts, known: &Data, is_short: bool) -> [String; FACTS.len()] {
    let some = |is_known: bool, text: String| if is_known { text } else { String::new() };
    let release = release(known);
    // The file knows the name that belongs to the number, but only as long as it is about the same system.
    let system =
        if facts.system.contains(&release) { facts.system.clone() } else { format!("NixOS {release}") };
    let machine = if is_short { "" } else { std::env::consts::ARCH };
    let threads = words::count(facts.threads, "thread").replace(' ', "\u{a0}");
    let threads = some(facts.threads > 0 && !is_short, format!(", {threads}"));
    let disk = known.disk.map(|disk| format!("{} free", words::part_of(disk.left, disk.size, words::size)));
    let running = known.running();
    let running = running.map(|one| format!("{}, made {}", one.number, words::ago(one.created)));
    let card = |number: usize| facts.graphics.get(number).cloned().unwrap_or_default();
    [
        some(!system.is_empty(), format!("{system} {machine}").trim_end().into()),
        facts.model.clone(),
        some(!facts.kernel.is_empty(), format!("Linux {}", facts.kernel)),
        words::span(facts::uptime()),
        match known.usage.packages {
            0 => "not counted yet".into(),
            count => words::thousands(count),
        },
        facts.shell.clone(),
        facts.desktop.clone(),
        some(!facts.processor.is_empty(), format!("{}{threads}", facts.processor)),
        card(0),
        card(1),
        some(facts.memory > 0, words::memory(facts.memory)),
        disk.unwrap_or_default(),
        running.unwrap_or_default(),
    ]
}

/// The colors of the theme, as every program of this kind shows them at the end.
fn swatches() -> gtk::DrawingArea {
    let colors: [fn(&Palette) -> Color; 7] = [
        |palette| palette.primary,
        |palette| palette.secondary,
        |palette| palette.tertiary,
        |palette| palette.error,
        |palette| palette.on_surface,
        |palette| palette.on_surface_variant,
        |palette| palette.outline,
    ];
    let (side, tall, gap) = (px(24.0), px(12.0), px(6.0));
    let width = (side + gap) * colors.len() as i32 - gap;
    let area = gtk::DrawingArea::builder().content_width(width).content_height(tall).build();
    area.set_halign(Align::Start);
    area.set_margin_top(px(10.0));
    area.set_accessible_role(gtk::AccessibleRole::Presentation);
    area.set_draw_func(move |_, context, _, _| {
        let look = look();
        for (at, color) in colors.iter().enumerate() {
            let place = (f64::from(at as i32 * (side + gap)), 0.0, f64::from(side), f64::from(tall));
            rounded(context, place, f64::from(pxf(3.0) * look.corners));
            paint(context, color(&look.palette), 1.0);
            let _ = context.fill();
        }
    });
    area
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::generations::Generation;

    #[test]
    fn a_short_list_repeats_nothing() {
        let facts = Facts {
            system: "NixOS 26.11 (Zokor)".into(),
            processor: "AMD Ryzen 7 9700X".into(),
            threads: 16,
            memory: 32 << 30,
            ..Facts::default()
        };
        let running =
            Generation { number: 4, is_running: true, version: "26.11.2026".into(), ..Generation::default() };
        let mut known = Data { generations: vec![running], ..Data::default() };
        known.usage.packages = 1727;
        let of = |name: &str, values: &[String]| {
            values[FACTS.iter().position(|one| *one == name).unwrap()].clone()
        };
        let (long, short) = (values(&facts, &known, false), values(&facts, &known, true));
        assert_eq!(of("OS", &short), "NixOS 26.11 (Zokor)");
        assert!(of("OS", &long).starts_with("NixOS 26.11 (Zokor) "));
        assert_eq!(of("CPU", &long), "AMD Ryzen 7 9700X, 16\u{a0}threads");
        assert_eq!(of("CPU", &short), "AMD Ryzen 7 9700X");
        let lines = |values: Option<&[String]>, is_short: bool| {
            let has = |at: &usize| has_line(*at, values.map(|values| &*values[*at]), is_short);
            (0..FACTS.len()).filter(has).map(|at| FACTS[at]).collect::<Vec<_>>()
        };
        assert_eq!(lines(Some(&short), true), ["OS", "Uptime", "CPU"]);
        assert_eq!(lines(Some(&long), false), ["OS", "Uptime", "Packages", "CPU", "Memory", "Generation"]);
        assert_eq!((&*of("Packages", &long), &*of("Memory", &long)), ("1,727", "32.0 GiB"));
        // What nobody knows is left out in both.
        assert_eq!((&*of("Host", &long), &*of("GPU", &long)), ("", ""));
        // Before anything is known, there is room for what is likely.
        assert_eq!((lines(None, true).len(), lines(None, false).len()), (8, 12));
        assert_eq!(FACTS[SECOND_CARD], "GPU");
    }
}
