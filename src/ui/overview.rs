//! How the system is doing, in one look. The page is made of modules that stand on their own, and a map for each style
//! and width says where they are.

use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
    time::Duration,
};

use gtk::{Align, glib, pango, prelude::*};

use super::{
    App, activity, diff,
    drawings::{Lamps, paint, rounded},
    logo::{Logo, Mode, decoded},
    look,
    mosaic::{Air, Mosaic, Plan, Rows},
    motion,
    page::Page,
    pulse::Live,
    sheets,
    widgets::{background, card, clear, column, describe, icon, label, line, px, pxf, separator, titled},
    words,
};
use crate::{
    config::Style,
    engine::{
        facts::{self, Facts},
        pull::Commit,
        store::Kind,
        switches::Values,
    },
    paths,
    theme::{Color, Palette},
};

/// Where the modules are: i(dentity), c(pu), m(emory), x (graphics card), v(ram), d(isk), h(ealth), u(pdates), s(tore),
/// g(enerations), f(older of the configuration), k(eys). Health is only there when something is wrong.
const CONSOLE: [Plan; 6] = [
    Plan {
        from: 1180.0,
        map: &[
            "iiiiiicccmmm",
            "iiiiiixxxvvv",
            "iiiiiidddddd",
            "hhhhhhhhhhhh",
            "uuuussssgggg",
            "ffffffffkkkk",
        ],
    },
    // The facts keep the room that their longest lines need.
    Plan {
        from: 1110.0,
        map: &[
            "iiiiiiiiiiiiiicccccmmmmm",
            "iiiiiiiiiiiiiixxxxxvvvvv",
            "iiiiiiiiiiiiiidddddddddd",
            "hhhhhhhhhhhhhhhhhhhhhhhh",
            "uuuuuuuussssssssgggggggg",
            "ffffffffffffffffkkkkkkkk",
        ],
    },
    Plan {
        from: 980.0,
        map: &[
            "iiiiiiiiiiiiiiiiiiiiiiiiiicccccccccccmmmmmmmmmmm",
            "iiiiiiiiiiiiiiiiiiiiiiiiiixxxxxxxxxxxvvvvvvvvvvv",
            "iiiiiiiiiiiiiiiiiiiiiiiiiidddddddddddddddddddddd",
            "hhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhh",
            "uuuuuuuuuuuuuuuussssssssssssssssgggggggggggggggg",
            "ffffffffffffffffffffffffffffffffkkkkkkkkkkkkkkkk",
        ],
    },
    Plan {
        from: 860.0,
        map: &["iiiicc", "iiiimm", "iiiixx", "iiiivv", "dddddd", "hhhhhh", "uussgg", "fffkkk"],
    },
    Plan { from: 480.0, map: &["ii", "cm", "xv", "dd", "hh", "us", "gg", "ff", "kk"] },
    Plan { from: 0.0, map: &["i", "h", "u", "s", "g", "f", "c", "m", "x", "v", "d", "k"] },
];
/// The same for a computer whose graphics card says nothing.
const CONSOLE_PLAIN: [Plan; 4] = [
    Plan {
        from: 1180.0,
        map: &["iiiiiicccmmm", "iiiiiidddddd", "hhhhhhhhhhhh", "uuuussssgggg", "ffffffffkkkk"],
    },
    Plan { from: 860.0, map: &["iiiicc", "iiiimm", "iiiidd", "hhhhhh", "uussgg", "fffkkk"] },
    Plan { from: 480.0, map: &["ii", "cm", "dd", "hh", "us", "gg", "ff", "kk"] },
    Plan { from: 0.0, map: &["i", "h", "u", "s", "g", "f", "c", "m", "d", "k"] },
];
const OPEN: [Plan; 3] = [
    Plan {
        from: 960.0,
        map: &[
            "iiiiiiiiiiii",
            "ccccmmmmdddd",
            "xxxxxxvvvvvv",
            "hhhhhhhhhhhh",
            "uuusssgggfff",
            "kkkkkkkkkkkk",
        ],
    },
    Plan { from: 480.0, map: &["iiiiii", "ccmmdd", "xxxvvv", "hhhhhh", "uuusss", "gggfff", "kkkkkk"] },
    Plan { from: 0.0, map: &["i", "h", "u", "s", "g", "f", "c", "m", "x", "v", "d", "k"] },
];
const GAP: f32 = 16.0;

/// The logo beside the facts, or above them. Without a frame both stand in the middle of the page.
const FRAMED: [Plan; 4] = [
    Plan { from: 640.0, map: &["llllfffff"] },
    Plan { from: 600.0, map: &["lllffff"] },
    Plan { from: 480.0, map: &["lllfffff"] },
    Plan { from: 0.0, map: &["l", "f"] },
];
const CENTERED: [Plan; 3] = [
    Plan { from: 1100.0, map: &["..llllllfffffff."] },
    Plan { from: 520.0, map: &["lf"] },
    Plan { from: 0.0, map: &["l", "f"] },
];

const KEYS: [Plan; 2] = [
    Plan { from: 520.0, map: &["ab", "cd", "ef"] },
    Plan { from: 0.0, map: &["a", "b", "c", "d", "e", "f"] },
];
/// The same without a frame. One row has no room for the way to the generations, which stand right above it.
const BAR: [Plan; 4] = [
    Plan { from: 1180.0, map: &["abcdf"] },
    Plan { from: 700.0, map: &["abc", "dfe"] },
    Plan { from: 400.0, map: &["ab", "cd", "fe"] },
    Plan { from: 0.0, map: &["a", "b", "c", "d", "f", "e"] },
];

/// Seconds after which the sizes of the store are weighed again.
const OLD: i64 = 24 * 60 * 60;
/// A disk with less left than this part is nearly full.
const FULL: f64 = 0.05;

/// What stays the same while the page is written anew, because it moves on its own.
pub struct Scene {
    /// The interface size and the style it was made for.
    made_for: (f32, Style),
    page: Mosaic,
    identity: Rc<Identity>,
    _live: Rc<Live>,
    /// The store is weighed once at most, or a store that cannot be read would be asked forever.
    has_weighed: Cell<bool>,
}

impl App {
    fn scene(self: &Rc<Self>) -> Rc<Scene> {
        if let Some(scene) = &*self.overview.borrow()
            && scene.made_for == (super::scale(), look().style)
        {
            return Rc::clone(scene);
        }
        let live = Live::new();
        let scene = Rc::new(Scene {
            made_for: (super::scale(), look().style),
            page: Mosaic::new(
                match () {
                    _ if !is_console() => &OPEN,
                    _ if live.has_graphics() => &CONSOLE,
                    _ => &CONSOLE_PLAIN,
                },
                GAP,
            ),
            identity: Rc::new(Identity::new()),
            _live: Rc::clone(&live),
            has_weighed: Cell::default(),
        });
        scene.page.set_vexpand(true);
        scene.page.put('i', &scene.identity.widget);
        for (letter, widget) in live.widgets() {
            scene.page.put(letter, widget);
        }
        self.overview.replace(Some(Rc::clone(&scene)));
        let app = Rc::clone(self);
        // Uptime goes on while somebody looks at it.
        repeat(&scene.identity.list, Duration::from_secs(30), move |_| app.scene().identity.fill(&app));
        let app = Rc::clone(self);
        background(
            || Ok(Facts::read()),
            move |facts| {
                let scene = app.scene();
                // Without them, the page has empty places.
                let _ = scene.identity.facts.set(facts.unwrap_or_default());
                scene.identity.fill(&app);
            },
        );
        scene
    }

    /// Builds what the configuration says, without updates.
    pub(super) fn build_again(self: &Rc<Self>) {
        self.prepare(Default::default(), Values::new(), Vec::new());
    }

    /// Shows the configuration in the file manager of the desktop.
    pub(super) fn open_configuration(self: &Rc<Self>) {
        let Some(place) = self.data.borrow().place.clone() else { return };
        let come_back = self.step_aside();
        let app = Rc::clone(self);
        let folder = gtk::gio::File::for_path(place.folder);
        let then = move |result: Result<(), glib::Error>| {
            if let Err(error) = result {
                come_back();
                app.tell(format!("Cannot open the folder: {error}"), true);
            }
            // The folder is what somebody wants to see now, so the panel stays away.
        };
        gtk::FileLauncher::new(Some(&folder)).launch(gtk::Window::NONE, gtk::gio::Cancellable::NONE, then);
    }

    pub(super) fn ask_restart(self: &Rc<Self>) {
        let app = Rc::clone(self);
        let text = "Everything that is open closes. Save your work first.";
        sheets::confirm(self, "Restart the computer?", text, "Restart", move || app.restart());
    }
}

fn is_console() -> bool {
    look().style == Style::Console
}

pub fn fill(app: &Rc<App>, content: &gtk::Box) {
    let scene = app.scene();
    let page = &scene.page;
    let is_new = page.parent().is_none_or(|parent| parent != *content);
    if is_new {
        clear(content);
        // A window that was closed may still hold it.
        if let Some(parent) = page.parent().and_downcast::<gtk::Box>() {
            parent.remove(page);
        }
        content.append(page);
    }
    weigh(app, &scene);
    scene.identity.fill(app);
    let first = Need::first(app);
    match health(app, first) {
        Some(health) => page.put('h', &health),
        None => page.take('h'),
    }
    page.put('u', &updates(app, first));
    page.put('s', &store(app, first));
    page.put('g', &generations(app));
    page.put('f', &configuration(app, first));
    page.put('k', &shortcuts(app, first));
    if is_new {
        page.arrive();
        scene.identity.arrive();
    }
}

/// The number of packages and the sizes come from the store, which takes a while to read.
fn weigh(app: &Rc<App>, scene: &Scene) {
    let is_old = {
        let data = app.data.borrow();
        let age = crate::engine::check::now() - data.usage.time;
        data.is_loaded && (data.usage.packages == 0 || age > OLD)
    };
    if is_old && !app.is_working() && !scene.has_weighed.replace(true) {
        app.weigh();
    }
}

/// What needs somebody the most. The module that belongs to it is the one that stands out.
#[derive(Clone, Copy, PartialEq)]
enum Need {
    Updates,
    Restart,
    Configuration,
    Storage,
    /// All is well, and there is only one thing left to do.
    Look,
}

impl Need {
    fn first(app: &App) -> Self {
        let data = app.data.borrow();
        let is_full = data.disk.is_some_and(|disk| (disk.left as f64) < disk.size as f64 * FULL);
        match () {
            _ if app.is_working() || app.busy.checking.get() || !data.is_loaded => Self::Updates,
            _ if data.place.is_none() => Self::Configuration,
            _ if data.prepared.is_some() => Self::Updates,
            _ if data.needs_restart => Self::Restart,
            _ if is_full => Self::Storage,
            _ if !data.news().is_empty() => Self::Updates,
            _ if data.remote.as_ref().is_some_and(|remote| !remote.waiting.is_empty()) => Self::Configuration,
            _ if data.pending() > 0 => Self::Configuration,
            _ => Self::Look,
        }
    }
}

// The frame that all modules share

/// Small words of data, which the console writes in monospace.
fn data(text: &str) -> gtk::Label {
    label(text, &["data", if is_console() { "mono" } else { "caption" }])
}

/// Two texts at both ends of a line.
fn ends(left: &impl IsA<gtk::Widget>, right: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = line(12.0);
    left.set_hexpand(true);
    left.set_halign(Align::Start);
    row.append(left);
    row.append(right);
    row
}

/// "3 sources have news": the number is what somebody sees from far away.
fn figure(large: &str, rest: &str) -> gtk::Box {
    let row = line(8.0);
    let large = label(large, &["title", "version"]);
    // The number stays whole, and words give way to it.
    if !rest.is_empty() {
        large.set_ellipsize(pango::EllipsizeMode::None);
    }
    for part in [large, label(rest, &["dim"])] {
        part.set_valign(Align::Baseline);
        row.append(&part);
    }
    row
}

/// A module that leads to a page. What matters stands at the top and the details at the bottom, so that both line up
/// with those of the neighbours.
fn way(
    title: &str,
    aside: &str,
    top: &[gtk::Widget],
    foot: Option<&gtk::Widget>,
    is_first: bool,
    action: impl Fn() + 'static,
) -> gtk::Button {
    let whole = card(4.0);
    top.iter().for_each(|part| whole.append(part));
    if let Some(foot) = foot {
        foot.set_vexpand(true);
        foot.set_valign(Align::End);
        foot.set_margin_top(px(if is_console() { 12.0 } else { 24.0 }));
        whole.append(foot);
    }
    let has_aside = !aside.is_empty();
    let aside = data(aside);
    let content = if is_console() {
        titled(title, has_aside.then_some(aside.upcast_ref()), &whole)
    } else {
        // The title is a part of the card here, because all of it is one button.
        whole.remove_css_class("card");
        let head = ends(&label(title, &["key"]), &aside);
        head.set_margin_bottom(px(8.0));
        whole.prepend(&head);
        whole.upcast()
    };
    let button = gtk::Button::builder().child(&content).css_classes(["way"]).build();
    if !is_console() {
        button.add_css_class("filled");
    }
    if is_first {
        button.add_css_class("primary");
    }
    button.set_vexpand(false);
    button.connect_clicked(move |_| action());
    button
}

// Who this is

/// Logo and facts, as programs like fastfetch show them.
struct Identity {
    widget: gtk::Widget,
    logo: Logo,
    /// User and computer, or both in one title.
    names: Vec<gtk::Label>,
    /// The version, in the line of the frame.
    release: gtk::Label,
    /// The value of every fact, with everything in its row.
    rows: Vec<(gtk::Label, [gtk::Widget; 3])>,
    list: gtk::Box,
    facts: OnceCell<Facts>,
    values: RefCell<Vec<String>>,
    /// Seconds since the values began to appear.
    passed: Cell<f64>,
    arrives: Cell<bool>,
}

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
/// The least height of a line of the list, and the one it takes where there is room.
const LINE: (f32, f32) = (20.0, 23.0);
/// How long a value takes to be decoded, and how much later the next one begins, in seconds.
const DECODES: (f64, f64) = (0.5, 0.045);

impl Identity {
    fn new() -> Self {
        let logo = Logo::new();
        logo.set_vexpand(true);
        logo.set_has_tooltip(false);
        logo.update_property(&[gtk::accessible::Property::Label("NixOS")]);
        let list = column(0.0);
        list.set_valign(Align::Center);
        let mut names = Vec::new();
        if !is_console() {
            let name = line(0.0);
            for (text, color) in [("", "accent"), ("@", "quiet"), ("", "second")] {
                let part = label(text, &["title", "large", color]);
                part.set_ellipsize(pango::EllipsizeMode::None);
                name.append(&part);
                if text.is_empty() {
                    names.push(part);
                }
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
        // The configuration has more use for the room that is left.
        widget.set_vexpand(!is_console());
        Self {
            widget,
            logo,
            names,
            release,
            rows,
            list,
            facts: OnceCell::new(),
            values: RefCell::default(),
            passed: Cell::new(f64::MAX),
            arrives: Cell::default(),
        }
    }

    /// Brings everything in line with the data. What is not known yet stays empty, what nobody can know is left out.
    fn fill(&self, app: &App) {
        let data = app.data.borrow();
        if let Some(running) = data.running() {
            self.logo.set_text(running.path.trim_start_matches("/nix/store/"));
        }
        self.logo.set_mode(match () {
            _ if app.is_working() => Mode::Shining,
            _ if app.busy.checking.get() => Mode::Looking,
            _ => Mode::Done,
        });
        self.logo.queue_draw();
        let Some(facts) = self.facts.get().filter(|_| data.is_loaded) else { return };
        match &self.names[..] {
            [user, host] => {
                user.set_label(&facts.user);
                host.set_label(&facts.host);
            }
            names => names.iter().for_each(|name| name.set_label(&format!("{}@{}", facts.user, facts.host))),
        }
        self.list
            .update_property(&[gtk::accessible::Property::Label(&format!("{}@{}", facts.user, facts.host))]);
        let running = data.running();
        let card = |number: usize| facts.graphics.get(number).cloned().unwrap_or_default();
        let some = |is_known: bool, text: String| if is_known { text } else { String::new() };
        let release = running.map(|one| words::release(&one.version)).unwrap_or_default();
        self.release.set_label(&release);
        // The file knows the name that belongs to the number, but only as long as it is about the same system.
        let system =
            if facts.system.contains(&release) { &facts.system } else { &format!("NixOS {release}") };
        let threads = words::count(facts.threads, "thread").replace(' ', "\u{a0}");
        let threads = some(facts.threads > 0, format!(", {threads}"));
        let disk = data.disk;
        let disk = disk.map(|disk| format!("{} free", words::part_of(disk.left, disk.size, words::size)));
        let packages = data.usage.packages;
        let values = [
            some(!system.is_empty(), format!("{system} {}", std::env::consts::ARCH)),
            facts.model.clone(),
            some(!facts.kernel.is_empty(), format!("Linux {}", facts.kernel)),
            words::span(facts::uptime()),
            some(packages > 0, words::thousands(packages)),
            facts.shell.clone(),
            facts.desktop.clone(),
            some(!facts.processor.is_empty(), format!("{}{threads}", facts.processor)),
            card(0),
            card(1),
            some(facts.memory > 0, words::memory(facts.memory)),
            disk.unwrap_or_default(),
            running
                .map(|one| format!("{}, made {}", one.number, words::ago(one.created)))
                .unwrap_or_default(),
        ];
        for ((_, row), value) in self.rows.iter().zip(&values) {
            row.iter().for_each(|widget| widget.set_visible(!value.is_empty()));
        }
        if self.values.borrow().is_empty() && self.passed.get() < f64::MAX {
            // They arrive only now, although the page has been there for a moment.
            self.passed.set(0.0);
        }
        self.values.replace(values.into());
        self.write();
    }

    /// The logo comes piece by piece, and the values are decoded from the top to the bottom.
    fn arrive(self: &Rc<Self>) {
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
            if part >= 1.0 { label.set_label(value) } else { label.set_label(&decoded(value, part)) }
        }
    }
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

/// Shows the whole text to a pointer where there was no room for it.
fn whole_on_hover(label: &gtk::Label) {
    label.set_has_tooltip(true);
    label.connect_query_tooltip(|label, _, _, _, tooltip| {
        tooltip.set_text(Some(&label.text()));
        label.layout().is_ellipsized()
    });
}

/// Does something again and again for as long as the widget exists, and only while somebody can see it.
fn repeat<W: IsA<gtk::Widget>>(widget: &W, every: Duration, step: impl Fn(&W) + 'static) {
    let widget = widget.downgrade();
    glib::timeout_add_local(every, move || {
        let Some(widget) = widget.upgrade() else { return glib::ControlFlow::Break };
        if widget.is_mapped() {
            step(&widget);
        }
        glib::ControlFlow::Continue
    });
}

// What Nix has to say

/// What the job, the sources or the system that waits have to say, whichever matters most.
fn updates(app: &Rc<App>, first: Need) -> gtk::Button {
    let is_first = matches!(first, Need::Updates | Need::Restart);
    let going = Rc::clone(app);
    let go = |page: Page| move || going.go(page);
    if let Some(job) = &*app.job.borrow() {
        return progress(job, is_first, go(Page::Activity));
    }
    let known = app.data.borrow();
    let news = known.news();
    let sources = words::count(known.inputs.len(), "source");
    let names = |list: &mut dyn Iterator<Item = &String>| list.cloned().collect::<Vec<_>>().join(", ");
    let all = names(&mut known.inputs.iter().map(|input| &input.name));
    let checked = if known.check.time > 0 && !known.inputs.is_empty() {
        words::ago(known.check.time)
    } else {
        String::new()
    };
    let say = |large: &str, rest: &str, detail: &str, foot: &gtk::Box, action: Box<dyn Fn()>| {
        let top = [figure(large, rest).upcast(), data(detail).upcast()];
        way("Updates", &checked, &top, Some(foot.upcast_ref()), is_first, action)
    };
    let plain = |text: &str| ends(&data(text), &data(""));
    if let Some(prepared) = known.prepared.as_ref().filter(|_| known.is_loaded) {
        let (large, detail) = if prepared.is_same {
            ("Nothing changes", "The build is the system you have")
        } else {
            ("Ready", "The new system is built")
        };
        let foot = if prepared.is_same {
            plain("There is nothing to switch to")
        } else if prepared.changes.list.iter().all(|change| change.kind == Kind::Rebuilt) {
            plain("The same packages, with other settings")
        } else {
            ends(&diff::counts(&prepared.changes, false), &data(&words::growth(prepared.changes.growth)))
        };
        let rest = if prepared.is_same { "" } else { "to switch" };
        return say(large, rest, detail, &foot, Box::new(go(Page::Activity)));
    }
    if first == Need::Restart {
        let asking = Rc::clone(app);
        let detail = "The new kernel starts with the computer";
        return say(
            "Restart",
            "to finish",
            detail,
            &plain("Ask to restart"),
            Box::new(move || asking.ask_restart()),
        );
    }
    let count = news.len();
    let go = Box::new(go(Page::Updates));
    match () {
        _ if !known.is_loaded => say("Reading", "", "The state of your system", &plain(""), go),
        _ if app.busy.checking.get() => say("Looking", "", &all, &plain(&format!("Asking {sources}")), go),
        _ if known.lock_problem.is_some() => {
            say("Unknown", "", &known.about_sources(), &plain("Nobody knows which sources there are"), go)
        }
        _ if known.inputs.is_empty() => {
            say("No sources", "", "They come with a configuration", &plain(""), go)
        }
        _ if known.check.time == 0 => say("Not checked", "yet", &all, &plain(&sources), go),
        _ if count == 0 && known.check.summary(known.watched()).silent > 0 => {
            say("No answer", "from some", &all, &plain(&known.about_sources()), go)
        }
        _ if count == 0 => say("Up to date", "", &all, &plain(&format!("{sources}, nothing newer")), go),
        _ => {
            let preview = app.preview.borrow();
            let preview = preview.as_ref().filter(|preview| !preview.changes.list.is_empty());
            let foot = match preview {
                Some(preview) => {
                    let size = preview.exact.as_ref().filter(|exact| exact.download > 0);
                    let size = size.map(|exact| format!("{} to load", words::size(exact.download)));
                    ends(&diff::counts(&preview.changes, false), &data(&size.unwrap_or_default()))
                }
                None => plain("The packages are not known yet"),
            };
            let rest = if count == 1 { "source has news" } else { "sources have news" };
            say(&count.to_string(), rest, &names(&mut news.iter().map(|(name, _)| name)), &foot, go)
        }
    }
}

/// A job that is running. It keeps itself up to date.
fn progress(job: &super::jobs::Job, is_first: bool, action: impl Fn() + 'static) -> gtk::Button {
    let (percent, lamps) = (label("", &["title", "version"]), Lamps::new());
    percent.set_ellipsize(pango::EllipsizeMode::None);
    let words = data("");
    let live = job.live.clone();
    let show = {
        let (words, lamps) = (words.clone(), lamps.clone());
        move |percent: &gtk::Label| {
            let state = live.lock();
            percent.set_label(&format!("{:.0} %", state.progress() * 100.0));
            words.set_label(&activity::sentence(&state));
            lamps.show(&[(state.progress(), 1.0)]);
        }
    };
    show(&percent);
    repeat(&percent, Duration::from_millis(250), show);
    way(&job.title, "", &[percent.upcast(), words.upcast()], Some(lamps.area.upcast_ref()), is_first, action)
}

/// How much of the disk Nix has, and how much of that could go.
fn store(app: &Rc<App>, first: Need) -> gtk::Button {
    let known = app.data.borrow();
    let usage = &known.usage;
    let is_first = first == Need::Storage;
    let going = Rc::clone(app);
    let go = move || going.go(Page::Storage);
    let title = "Nix store";
    let left = known.disk.map(|disk| format!("{} free", words::size(disk.left))).unwrap_or_default();
    if usage.total == 0 {
        let (large, detail) = match () {
            _ if !known.is_loaded => ("Reading", ""),
            _ if app.busy.weighing.get() => ("Weighing", "Reading the whole store once"),
            _ => ("Not weighed", "The page Storage reads the whole store"),
        };
        let top = [figure(large, "").upcast(), data(detail).upcast()];
        return way(title, "", &top, Some(ends(&data(""), &data(&left)).upcast_ref()), is_first, go);
    }
    let size = words::size(usage.total);
    let (number, unit) = size.split_once(' ').unwrap_or((&size, ""));
    let detail = format!("{} packages in use", words::thousands(usage.packages));
    let foot = column(6.0);
    let mut aside = String::new();
    if let Some(disk) = known.disk.filter(|disk| disk.size > 0) {
        let part = |bytes: u64| bytes as f64 / disk.size as f64;
        let lamps = Lamps::new();
        // What could go is darker than what is needed.
        lamps.show(&[(part(usage.total.saturating_sub(usage.free)), 1.0), (part(usage.free), 0.45)]);
        foot.append(&lamps.area);
        aside = format!("{:.0} %", part(usage.total) * 100.0);
    }
    let free = match usage.free {
        ..1_000_000 => "all of it is needed".to_string(),
        free => format!("{} can go", words::size(free)),
    };
    foot.append(&ends(&data(&free), &data(&left)));
    way(
        title,
        &aside,
        &[figure(number, unit).upcast(), data(&detail).upcast()],
        Some(foot.upcast_ref()),
        is_first,
        go,
    )
}

/// One block for every generation that exists. The running one stands out.
fn generations(app: &Rc<App>) -> gtk::Button {
    let known = app.data.borrow();
    let list = &known.generations;
    let going = Rc::clone(app);
    let go = move || going.go(Page::Generations);
    let title = "Generations";
    let Some(newest) = list.first() else {
        let (large, detail) =
            if known.is_loaded { ("None", "This system has no list of them") } else { ("Reading", "") };
        let top = [figure(large, "").upcast(), data(detail).upcast()];
        return way(title, "", &top, None, false, go);
    };
    let blocks = line(6.0);
    blocks.set_homogeneous(true);
    let block = |text: &str, classes: &[&str]| {
        let block = label(text, &["block"]);
        block.set_ellipsize(pango::EllipsizeMode::None);
        block.set_xalign(0.5);
        classes.iter().for_each(|class| block.add_css_class(class));
        blocks.append(&block);
    };
    // Only as many as there is room for. The newest matter the most.
    let shown = if is_console() { 7 } else { 6 };
    let hidden = if list.len() > shown { list.len() - shown + 1 } else { 0 };
    if hidden > 0 {
        block(&format!("+{hidden}"), &["rest"]);
    }
    // In the order in which they were made.
    for one in list[..list.len() - hidden].iter().rev() {
        let class = match () {
            _ if one.is_running => "running",
            _ if one.is_next => "next",
            _ => "old",
        };
        block(&one.number.to_string(), &[class]);
    }
    for _ in list.len()..shown {
        // A few of them do not have to fill the whole width.
        block("", &["none"]);
    }
    let detail = match list.iter().find(|one| one.is_next && !one.is_running) {
        Some(next) => format!("{} starts next", next.number),
        None => format!("Changed {}", words::ago(newest.created)),
    };
    let aside = known.running().map(|one| format!("{} is running", one.number)).unwrap_or_default();
    let top = [figure(&list.len().to_string(), "on this computer").upcast(), data(&detail).upcast()];
    way(title, &aside, &top, Some(blocks.upcast_ref()), false, go)
}

fn configuration(app: &Rc<App>, first: Need) -> gtk::Button {
    let known = app.data.borrow();
    let is_first = first == Need::Configuration;
    let title = "Configuration";
    let going = Rc::clone(app);
    let go = |page: Page| move || going.go(page);
    let Some(place) = &known.place else {
        let (large, detail) = if known.is_loaded {
            ("Not found", "Choose the folder with your flake.nix")
        } else {
            ("Reading", "")
        };
        let top = [figure(large, "").upcast(), data(detail).upcast()];
        return way(title, "", &top, None, is_first, go(Page::Settings));
    };
    let pending = known.pending();
    let mut page = if known.catalog.is_some() { Page::System } else { Page::Settings };
    // What waits for somebody comes first, and what is only good to know fills the rest.
    let mut lines: Vec<(&str, String)> = Vec::new();
    let mut calm: Vec<(&str, String)> = Vec::new();
    let mut branch = "not a Git folder".to_string();
    if pending > 0 {
        lines.push(("Switches", format!("{pending} not in use yet")));
    }
    if let Some(remote) = &known.remote {
        branch.clone_from(&remote.branch);
        if let Some(newest) = remote.waiting.first() {
            page = Page::Updates;
            let count = words::count(remote.waiting.len(), "new commit");
            lines.push(("Server", format!("{count}, {}", words::ago(newest.time))));
        }
        if remote.ahead > 0 {
            let count = words::count(remote.ahead, "commit");
            lines.push(("Server", format!("{count} not there yet")));
        }
        if remote.changed > 0 {
            let count = words::count(remote.changed, "file");
            lines.push(("Changes", format!("{count} in no commit")));
        } else {
            calm.push(("Changes", "none".into()));
        }
        if let Some(last) = remote.recent.first().filter(|_| !is_console()) {
            calm.push(("Commit", format!("{}, {}", words::ago(last.time), last.title)));
        }
    }
    let nixpkgs = known.inputs.iter().find(|input| input.origin.is_nixpkgs() && input.modified > 0);
    calm.extend(nixpkgs.map(|input| ("Nixpkgs", words::age(input.modified))));
    lines.extend(calm);
    let folder = label(&paths::display(&place.folder), &[if is_console() { "mono" } else { "heading" }]);
    folder.set_ellipsize(pango::EllipsizeMode::Start);
    let rest = column(8.0);
    rest.append(&separator());
    let table = gtk::Grid::builder().column_spacing(px(16.0)).row_spacing(px(6.0)).build();
    let mono = if is_console() { "mono" } else { "version" };
    for (row, (key, value)) in (0..).zip(lines.iter().take(3)) {
        let (key, value) = (label(key, &["fact", mono]), label(value, &[mono]));
        key.set_ellipsize(pango::EllipsizeMode::None);
        value.set_hexpand(true);
        whole_on_hover(&value);
        table.attach(&key, 0, row, 1, 1);
        table.attach(&value, 1, row, 1, 1);
    }
    rest.append(&table);
    let recent = known.remote.as_ref().map(|remote| &remote.recent[..]).unwrap_or_default();
    if is_console() && !recent.is_empty() {
        rest.append(&separator());
        rest.append(&commits(recent));
        rest.set_vexpand(true);
    }
    let top = [ends(&folder, &data(&branch)).upcast(), rest.upcast()];
    let module = way(title, &place.host, &top, None, is_first, go(page));
    // Without frames, the room that is left belongs to the logo.
    module.set_vexpand(is_console());
    module
}

/// The last commits of the configuration, as many as there is room for.
fn commits(list: &[Commit]) -> Rows {
    let rows = Rows::new();
    rows.set_vexpand(true);
    for commit in list {
        let row = line(12.0);
        row.add_css_class("commit");
        let id = label(&commit.id, &["mono", "dim"]);
        id.set_ellipsize(pango::EllipsizeMode::None);
        let title = label(&commit.title, &["mono"]);
        title.set_hexpand(true);
        whole_on_hover(&title);
        let time = data(&words::ago(commit.time));
        time.set_ellipsize(pango::EllipsizeMode::None);
        row.append(&id);
        row.append(&title);
        row.append(&time);
        rows.add(&row);
    }
    rows
}

/// What people do often, each with its keys.
fn shortcuts(app: &Rc<App>, first: Need) -> gtk::Widget {
    let grid = if is_console() { Mosaic::new(&KEYS, 4.0) } else { Mosaic::new(&BAR, 8.0) };
    let has_place = app.data.borrow().place.is_some();
    let is_free = !app.is_working() && !app.busy.checking.get();
    let number = |page: Page| Page::ALL.iter().position(|one| *one == page).unwrap_or_default() + 1;
    let add = |letter: char, symbol: &str, name: &str, keys: &str, action: fn(&Rc<App>)| {
        let inside = line(10.0);
        inside.append(&icon(symbol));
        let words = label(name, if is_console() { &["mono"] } else { &[] });
        words.set_hexpand(true);
        inside.append(&words);
        let keys = label(keys, &["keys"]);
        keys.set_ellipsize(pango::EllipsizeMode::None);
        inside.append(&keys);
        let button = gtk::Button::builder().child(&inside).css_classes(["shortcut"]).build();
        let app = Rc::clone(app);
        button.connect_clicked(move |_| action(&app));
        grid.put(letter, &button);
        button
    };
    let build = add('a', "play", "Rebuild", "Ctrl B", App::build_again);
    describe(&build, "Builds what the configuration says, without updates");
    build.set_sensitive(is_free && has_place);
    let check = add('b', "refresh", "Check for updates", "Ctrl R", App::check);
    check.set_sensitive(is_free && has_place);
    if first == Need::Look {
        check.add_css_class("primary");
    }
    add('c', "search", "Search programs", "Ctrl F", App::search_programs);
    let folder = add('d', "folder", "Open the folder", "Ctrl O", App::open_configuration);
    describe(&folder, "Opens the folder of the configuration");
    folder.set_sensitive(has_place);
    let keys = format!("Ctrl {}", number(Page::Generations));
    let back = add('e', "restore", "Go back", &keys, |app| app.go(Page::Generations));
    describe(&back, "Choose an older generation");
    let keys = format!("Ctrl {}", number(Page::Storage));
    add('f', "delete", "Clean up", &keys, |app| app.go(Page::Storage));
    if !is_console() {
        return grid.upcast();
    }
    let card = card(0.0);
    card.add_css_class("keyboard");
    card.append(&grid);
    titled("Shortcuts", None, &card)
}

/// One line about what is wrong with the computer, or nothing on a good day.
fn health(app: &App, first: Need) -> Option<gtk::Widget> {
    let known = app.data.borrow();
    let mut wrong = Vec::new();
    if let failed @ [_, ..] = &known.health.failed[..] {
        wrong.push(format!("{} failed: {}", words::count(failed.len(), "service"), failed.join(", ")));
    }
    if let Some(boot) = known.health.boot {
        wrong.push(format!("Only {} left on /boot, too little for one more kernel", words::size(boot.left)));
    }
    if known.needs_restart && first != Need::Restart {
        wrong.push("The kernel from before the last update still runs".into());
    }
    if wrong.is_empty() {
        return None;
    }
    let row = line(28.0);
    for text in wrong {
        let part = line(10.0);
        let words = label(&text, if is_console() { &["mono"] } else { &[] });
        whole_on_hover(&words);
        part.append(&icon("alert"));
        part.append(&words);
        row.append(&part);
    }
    let card = card(0.0);
    card.add_css_class("wrong");
    card.append(&row);
    if !is_console() {
        return Some(card.upcast());
    }
    let whole = titled("Attention", None, &card);
    whole.first_child().inspect(|head| head.add_css_class("wrong"));
    Some(whole)
}
