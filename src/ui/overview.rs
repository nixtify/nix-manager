//! How the system is doing, in one look. The page is made of modules that stand on their own: `PLANS` says where they
//! are, and every module is a function or a type that gives one widget.

use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
    time::Duration,
};

use gtk::{Align, glib, pango, prelude::*};

use super::{
    App, Page, activity,
    drawings::{Strip, paint, rounded},
    logo::{Logo, Mode, decoded},
    look,
    mosaic::{Mosaic, Plan},
    motion,
    pulse::Live,
    sheets,
    widgets::{background, clear, column, describe, icon, label, line, px, pxf},
    words,
};
use crate::{
    engine::{
        facts::{self, Facts},
        prepare::Prepared,
        store::Kind,
        switches::Values,
    },
    paths,
    theme::{Color, Palette},
};

/// Where the modules are: i(dentity), l(ive), h(ealth), u(pdates), g(enerations), s(torage), c(onfiguration),
/// k(eys). Health is only there when something is wrong.
const PLANS: [Plan; 3] = [
    Plan { from: 960.0, map: &["iiiiiiiillll", "hhhhhhhhhhhh", "uuugggsssccc", "kkkkkkkkkkkk"] },
    Plan { from: 480.0, map: &["ii", "ll", "hh", "ug", "sc", "kk"] },
    Plan { from: 0.0, map: &["i", "h", "u", "c", "g", "s", "l", "k"] },
];
const GAP: f32 = 16.0;

/// The logo beside the facts, or above them.
const IDENTITY: [Plan; 2] = [Plan { from: 500.0, map: &["llllfffff"] }, Plan { from: 0.0, map: &["l", "f"] }];
const KEYS: [Plan; 3] = [
    Plan { from: 900.0, map: &["abcdef"] },
    Plan { from: 420.0, map: &["abc", "def"] },
    Plan { from: 0.0, map: &["ab", "cd", "ef"] },
];

/// Seconds after which the sizes of the store are weighed again.
const OLD: i64 = 24 * 60 * 60;
/// A disk with less left than this part is nearly full.
const FULL: f64 = 0.05;

/// What stays the same while the page is written anew, because it moves on its own.
pub struct Scene {
    /// The interface size it was made for.
    scale: f32,
    page: Mosaic,
    identity: Rc<Identity>,
    _live: Rc<Live>,
    /// The store is weighed once at most, or a store that cannot be read would be asked forever.
    has_weighed: Cell<bool>,
}

impl App {
    fn scene(self: &Rc<Self>) -> Rc<Scene> {
        if let Some(scene) = &*self.overview.borrow()
            && scene.scale == super::scale()
        {
            return Rc::clone(scene);
        }
        let live = Live::new();
        let scene = Rc::new(Scene {
            scale: super::scale(),
            page: Mosaic::new(&PLANS, GAP),
            identity: Rc::new(Identity::new()),
            _live: Rc::clone(&live),
            has_weighed: Cell::default(),
        });
        scene.page.set_vexpand(true);
        scene.page.put('i', &scene.identity.widget);
        scene.page.put('l', &module(&Head::new("cpu", "Right now"), &live.widget));
        self.overview.replace(Some(Rc::clone(&scene)));
        let app = Rc::clone(self);
        // Uptime goes on while somebody looks at it.
        repeat(&scene.identity.list, Duration::from_secs(30), move |_| app.scene().identity.fill(&app));
        let app = Rc::clone(self);
        background(Facts::read, move |facts| {
            let scene = app.scene();
            let _ = scene.identity.facts.set(facts);
            scene.identity.fill(&app);
        });
        scene
    }

    /// Builds what the configuration says, without updates.
    pub(super) fn build_again(self: &Rc<Self>) {
        self.prepare(Default::default(), Values::new());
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
    page.put('g', &generations(app));
    page.put('s', &storage(app, first));
    page.put('c', &configuration(app, first));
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

/// The first line of a module: what it is about, and something short on the right.
struct Head {
    row: gtk::Box,
    aside: gtk::Label,
}

impl Head {
    fn new(symbol: &str, name: &str) -> Self {
        let row = line(8.0);
        row.append(&icon(symbol));
        let name = label(name, &["key"]);
        name.set_ellipsize(pango::EllipsizeMode::None);
        row.append(&name);
        let aside = label("", &["caption"]);
        aside.set_hexpand(true);
        aside.set_xalign(1.0);
        row.append(&aside);
        Self { row, aside }
    }

    fn say(self, aside: &str) -> Self {
        self.aside.set_label(aside);
        self
    }
}

/// A module that is only looked at.
fn module(head: &Head, body: &impl IsA<gtk::Widget>) -> gtk::Box {
    let whole = column(12.0);
    whole.add_css_class("module");
    whole.append(&head.row);
    whole.append(body);
    whole
}

/// A module that leads to a page: a large word, a picture, and what there is to know about it. The words stand at the
/// bottom, so that they line up with those of its neighbours.
fn way(
    head: Head,
    figure: &gtk::Label,
    picture: &impl IsA<gtk::Widget>,
    detail: &gtk::Label,
    is_first: bool,
    action: impl Fn() + 'static,
) -> gtk::Button {
    let whole = column(0.0);
    whole.append(&head.row);
    figure.add_css_class("figure");
    figure.set_vexpand(true);
    figure.set_valign(Align::End);
    figure.set_margin_top(px(10.0));
    whole.append(figure);
    // As tall as a line of text, because for some it is one.
    picture.set_height_request(px(18.0));
    picture.set_margin_top(px(4.0));
    picture.set_margin_bottom(px(6.0));
    whole.append(picture);
    detail.add_css_class("caption");
    whole.append(detail);
    let button = gtk::Button::builder().child(&whole).css_classes(["module"]).build();
    if is_first {
        button.add_css_class("primary");
    }
    button.connect_clicked(move |_| action());
    button
}

// Who this is

/// Logo and facts, as programs like fastfetch show them.
struct Identity {
    widget: gtk::Box,
    logo: Logo,
    title: [gtk::Label; 3],
    /// The value of every fact, with everything in its row.
    rows: Vec<(gtk::Label, [gtk::Widget; 2])>,
    list: gtk::Box,
    facts: OnceCell<Facts>,
    values: RefCell<Vec<String>>,
    /// Seconds since the values began to appear.
    passed: Cell<f64>,
    arrives: Cell<bool>,
}

const FACTS: [(&str, &str); 14] = [
    ("flake", "OS"),
    ("laptop", "Host"),
    ("kernel", "Kernel"),
    ("clock", "Uptime"),
    ("box", "Packages"),
    ("terminal", "Shell"),
    ("monitor", "Desktop"),
    ("cpu", "CPU"),
    ("graphics", "GPU"),
    ("graphics", "GPU"),
    ("memory", "Memory"),
    ("drive", "Disk"),
    ("layers", "Generation"),
    ("restore", "Last change"),
];
/// How long a value takes to be decoded, and how much later the next one begins, in seconds.
const DECODES: (f64, f64) = (0.5, 0.045);

impl Identity {
    fn new() -> Self {
        let logo = Logo::new();
        logo.set_vexpand(true);
        logo.set_has_tooltip(false);
        logo.update_property(&[gtk::accessible::Property::Label("NixOS")]);
        let list = column(10.0);
        list.set_valign(Align::Center);
        let head = line(0.0);
        let title = [
            label("", &["title", "accent"]),
            label("@", &["title", "quiet"]),
            label("", &["title", "second"]),
        ];
        title.iter().for_each(|part| head.append(part));
        list.append(&head);
        list.append(&super::widgets::separator());
        let table = gtk::Grid::builder().column_spacing(px(18.0)).row_spacing(px(5.0)).build();
        let rows = FACTS.iter().enumerate().map(|(at, (symbol, name))| {
            let key = line(10.0);
            key.add_css_class("fact");
            key.append(&icon(symbol));
            key.append(&label(name, &[]));
            let value = label("", &["version"]);
            value.set_hexpand(true);
            // Two lines where there is little room, and never more.
            value.set_wrap(true);
            value.set_lines(2);
            key.set_valign(Align::Start);
            value.set_valign(Align::Start);
            whole_on_hover(&value);
            table.attach(&key, 0, at as i32, 1, 1);
            table.attach(&value, 1, at as i32, 1, 1);
            (value.clone(), [key.upcast(), value.upcast()])
        });
        let rows = rows.collect();
        list.append(&table);
        list.append(&swatches());
        let sides = Mosaic::new(&IDENTITY, 28.0);
        sides.set_vexpand(true);
        sides.put('l', &logo);
        sides.put('f', &list);
        let widget = column(0.0);
        widget.add_css_class("module");
        widget.append(&sides);
        Self {
            widget,
            logo,
            title,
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
        self.title[0].set_label(&facts.user);
        self.title[2].set_label(&facts.host);
        self.list
            .update_property(&[gtk::accessible::Property::Label(&format!("{}@{}", facts.user, facts.host))]);
        let running = data.running();
        let card = |number: usize| facts.graphics.get(number).cloned().unwrap_or_default();
        let known =
            |number: usize, one: &str| if number > 0 { words::count(number, one) } else { String::new() };
        let with = |name: &str, more: String| match (name, more.as_str()) {
            ("", _) => String::new(),
            (name, "") => name.to_string(),
            (name, more) => format!("{name}, {more}"),
        };
        let release = running.map(|one| words::release(&one.version)).unwrap_or_default();
        // The file knows the name that belongs to the number, but only as long as it is about the same system.
        let system = match (&facts.system, release.as_str()) {
            (system, "") => system.clone(),
            (system, release) if system.contains(release) => system.clone(),
            (_, release) => format!("NixOS {release}"),
        };
        let disk =
            data.disk.map(|disk| format!("{} left of {}", words::size(disk.left), words::size(disk.size)));
        let values = [
            system,
            facts.model.clone(),
            if facts.kernel.is_empty() { String::new() } else { format!("Linux {}", facts.kernel) },
            words::span(facts::uptime()),
            if data.usage.packages > 0 { data.usage.packages.to_string() } else { String::new() },
            facts.shell.clone(),
            facts.desktop.clone(),
            with(&facts.processor, known(facts.threads, "thread")),
            card(0),
            card(1),
            if facts.memory > 0 { words::size(facts.memory) } else { String::new() },
            disk.unwrap_or_default(),
            running.map(|one| format!("{} of {}", one.number, data.generations.len())).unwrap_or_default(),
            running.map(|one| words::ago(one.created)).unwrap_or_default(),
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
    let colors: [fn(&Palette) -> Color; 8] = [
        |palette| palette.primary,
        |palette| palette.secondary,
        |palette| palette.tertiary,
        |palette| palette.error,
        |palette| palette.on_surface,
        |palette| palette.on_surface_variant,
        |palette| palette.outline,
        |palette| palette.surface_highest,
    ];
    let (side, gap) = (px(14.0), px(6.0));
    let width = (side + gap) * colors.len() as i32 - gap;
    let area = gtk::DrawingArea::builder().content_width(width).content_height(side).build();
    area.set_halign(Align::Start);
    area.set_margin_top(px(4.0));
    area.set_accessible_role(gtk::AccessibleRole::Presentation);
    area.set_draw_func(move |_, context, _, _| {
        let look = look();
        for (at, color) in colors.iter().enumerate() {
            let place = (f64::from(at as i32 * (side + gap)), 0.0, f64::from(side), f64::from(side));
            rounded(context, place, f64::from(pxf(4.0) * look.corners));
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
    let data = app.data.borrow();
    let head = Head::new("refresh", "Updates");
    let (figure, detail, strip) = (label("", &[]), label("", &[]), Strip::new());
    let is_first = matches!(first, Need::Updates | Need::Restart);
    let going = Rc::clone(app);
    let go = |page: Page| move || going.go(page);
    let checked = if data.check.time > 0 { words::ago(data.check.time) } else { String::new() };
    if let Some(job) = &*app.job.borrow() {
        let live = job.live.clone();
        let show = move |figure: &gtk::Label, detail: &gtk::Label, strip: &Strip| {
            let state = live.lock();
            figure.set_label(&format!("{:.0} %", state.progress() * 100.0));
            detail.set_label(&activity::sentence(&state));
            strip.fill(state.progress());
        };
        show(&figure, &detail, &strip);
        let (words, picture) = (detail.clone(), strip.clone());
        repeat(&figure, Duration::from_millis(250), move |figure| show(figure, &words, &picture));
        return way(head.say(&job.title), &figure, &strip.area, &detail, is_first, go(Page::Activity));
    }
    // One block for every source, and those with something new are lit.
    let news = data.news();
    let is_new = |name: &String| news.iter().any(|(new, _)| new == name);
    strip.blocks(data.inputs.iter().map(|input| if is_new(&input.name) { 1.0 } else { 0.25 }).collect());
    let say = |title: &str, text: String| {
        figure.set_label(title);
        detail.set_label(&text);
    };
    if let Some(prepared) = data.prepared.as_ref().filter(|_| data.is_loaded) {
        say("Ready to switch", ready(prepared));
        return way(head, &figure, &strip.area, &detail, is_first, go(Page::Activity));
    }
    if first == Need::Restart {
        say("Restart needed", "The new kernel starts with the computer".into());
        let asking = Rc::clone(app);
        return way(head, &figure, &strip.area, &detail, is_first, move || asking.ask_restart());
    }
    let preview = app.preview.borrow();
    let changes = preview.as_ref().map(|preview| &preview.changes.list[..]).unwrap_or_default();
    let sources = words::count(data.inputs.len(), "source");
    match () {
        _ if !data.is_loaded => say("Reading", "The state of your system".into()),
        _ if app.busy.checking.get() => say("Looking", format!("Asking {sources}")),
        _ if data.inputs.is_empty() => say("No sources", "They come with a configuration".into()),
        _ if data.check.time == 0 => say("Not checked yet", sources),
        _ if news.is_empty() => say("Up to date", format!("All {sources} are at their newest")),
        _ if changes.is_empty() => {
            say(&words::count(news.len(), "source"), "Something new, not known in detail yet".into());
        }
        _ => {
            let known = |one: &&crate::engine::store::Change| one.is_chosen && one.kind != Kind::Rebuilt;
            let names: Vec<&str> =
                changes.iter().filter(known).take(2).map(|one| one.name.as_str()).collect();
            let rest = changes.len() - names.len();
            let text = match rest {
                _ if names.is_empty() => format!("From {}", words::count(news.len(), "source")),
                0 => names.join(" and "),
                _ => format!("{} and {rest} more", names.join(", ")),
            };
            say(&words::count(changes.len(), "package"), text);
        }
    }
    way(head.say(&checked), &figure, &strip.area, &detail, is_first, go(Page::Updates))
}

fn ready(prepared: &Prepared) -> String {
    if prepared.is_same {
        return "The new build is the system you have".into();
    }
    format!("{} change", words::count(prepared.changes.list.len(), "package"))
}

/// One block for every generation that exists. The running one is lit.
fn generations(app: &Rc<App>) -> gtk::Button {
    let data = app.data.borrow();
    let head = Head::new("layers", "Generations");
    let strip = Strip::new();
    let list = &data.generations;
    let light = |one: &crate::engine::generations::Generation| match () {
        _ if one.is_running => 1.0,
        _ if one.is_next => 0.6,
        _ => 0.25,
    };
    // In the order in which they were made.
    strip.blocks(list.iter().rev().map(light).collect());
    let next = list.iter().find(|one| one.is_next && !one.is_running);
    let detail = match (next, list.last()) {
        (Some(next), _) => format!("{} starts next", next.number),
        (_, Some(oldest)) if list.len() > 1 => format!("The oldest is from {}", words::ago(oldest.created)),
        (_, Some(_)) => "Nothing to go back to yet".into(),
        _ if !data.is_loaded => String::new(),
        _ => "None found on this computer".into(),
    };
    let head = match data.running() {
        Some(running) => head.say(&format!("{} is running", running.number)),
        None => head,
    };
    let figure = if data.is_loaded { list.len().to_string() } else { "Reading".into() };
    let going = Rc::clone(app);
    let (figure, detail) = (label(&figure, &[]), label(&detail, &[]));
    way(head, &figure, &strip.area, &detail, false, move || going.go(Page::Generations))
}

fn storage(app: &Rc<App>, first: Need) -> gtk::Button {
    let data = app.data.borrow();
    let head = Head::new("drive", "Storage");
    let usage = &data.usage;
    let strip = Strip::new();
    let (figure, detail) = if usage.total > 0 {
        // From what is needed most to what nothing needs.
        let parts = [
            (usage.system, 1.0),
            (usage.older, 0.7),
            (usage.profiles + usage.other, 0.45),
            (usage.free, 0.2),
        ];
        strip.shares(parts.iter().map(|(size, light)| (*size as f64, *light)).collect());
        let detail = match usage.free {
            ..1_000_000 => "All of it is in use".to_string(),
            free => format!("{} not needed", words::size(free)),
        };
        (words::size(usage.total), detail)
    } else if app.busy.weighing.get() {
        ("Weighing".into(), "Reading the whole store once".into())
    } else {
        let text = if data.is_loaded { "Not weighed yet" } else { "" };
        (if data.is_loaded { "Store" } else { "Reading" }.to_string(), text.to_string())
    };
    let part = data.disk.filter(|disk| usage.total > 0 && disk.size > 0);
    let head = match part {
        Some(disk) if first == Need::Storage => head.say(&format!("{} left", words::size(disk.left))),
        Some(disk) => {
            head.say(&format!("{:.0} % of the disk", usage.total as f64 / disk.size as f64 * 100.0))
        }
        None => head,
    };
    let going = Rc::clone(app);
    let (figure, detail) = (label(&figure, &[]), label(&detail, &[]));
    way(head, &figure, &strip.area, &detail, first == Need::Storage, move || going.go(Page::Storage))
}

fn configuration(app: &Rc<App>, first: Need) -> gtk::Button {
    let data = app.data.borrow();
    let head = Head::new("folder", "Configuration");
    let is_first = first == Need::Configuration;
    let signs = line(12.0);
    let sign = |text: &str, class: &str| signs.append(&label(text, &["sign", class]));
    let going = Rc::clone(app);
    let go = |page: Page| move || going.go(page);
    let Some(place) = &data.place else {
        let (figure, detail) = if data.is_loaded {
            ("Not found", "Choose the folder with your flake.nix")
        } else {
            ("Reading", "")
        };
        let (figure, detail) = (label(figure, &[]), label(detail, &[]));
        return way(head, &figure, &signs, &detail, is_first, go(Page::Settings));
    };
    let pending = data.pending();
    let switches = words::count(pending, "changed switch").replace("switchs", "switches");
    let mut detail = "No changes that wait".to_string();
    let mut page = if data.catalog.is_some() { Page::System } else { Page::Settings };
    match &data.remote {
        Some(remote) => {
            sign(if remote.branch.is_empty() { "no branch" } else { &remote.branch }, "branch");
            let numbers = [
                (remote.waiting.len(), "↓", "new commit", "on the server"),
                (remote.ahead, "↑", "commit", "that only you have"),
                (remote.changed, "~", "changed file", "in no commit yet"),
            ];
            for (count, letter, _, _) in numbers.iter().filter(|(count, ..)| *count > 0) {
                sign(&format!("{letter}{count}"), if *letter == "↓" { "news" } else { "" });
            }
            let words = |(count, _, one, rest): &(usize, &str, &str, &str)| {
                format!("{} {rest}", words::count(*count, one))
            };
            let all: Vec<String> = numbers.iter().filter(|(count, ..)| *count > 0).map(words).collect();
            describe(&signs, &if all.is_empty() { "No changes".into() } else { all.join(", ") });
            if pending > 0 && remote.waiting.is_empty() {
                detail = format!("{switches} not in use yet");
            } else if let Some(most) = all.into_iter().next() {
                detail = most;
            }
            if !remote.waiting.is_empty() {
                page = Page::Updates;
            }
        }
        None => {
            sign("no Git", "branch");
            if pending > 0 {
                detail = format!("{switches} not in use yet");
            }
        }
    }
    let figure = label(&paths::display(&place.folder), &[]);
    figure.set_ellipsize(pango::EllipsizeMode::Start);
    way(head.say(&place.host), &figure, &signs, &label(&detail, &[]), is_first, go(page))
}

/// What people do often, each with its keys.
fn shortcuts(app: &Rc<App>, first: Need) -> gtk::Box {
    let grid = Mosaic::new(&KEYS, 8.0);
    let has_place = app.data.borrow().place.is_some();
    let is_free = !app.is_working() && !app.busy.checking.get();
    let number = |page: Page| Page::ALL.iter().position(|one| *one == page).unwrap_or_default() + 1;
    let add = |letter: char, symbol: &str, name: &str, keys: &str, action: fn(&Rc<App>)| {
        let inside = line(12.0);
        inside.append(&icon(symbol));
        let words = column(0.0);
        words.append(&label(name, &[]));
        words.append(&label(keys, &["keys"]));
        inside.append(&words);
        let button = gtk::Button::builder().child(&inside).css_classes(["shortcut"]).build();
        let app = Rc::clone(app);
        button.connect_clicked(move |_| action(&app));
        grid.put(letter, &button);
        button
    };
    let build = add('a', "play", "Build", "Ctrl B", App::build_again);
    describe(&build, "Builds what the configuration says, without updates");
    build.set_sensitive(is_free && has_place);
    let look = add('b', "refresh", "Look for updates", "Ctrl R", App::check);
    look.set_sensitive(is_free);
    if first == Need::Look {
        look.add_css_class("primary");
    }
    add('c', "search", "Search programs", "Ctrl F", App::search_programs);
    let folder = add('d', "folder", "Open the folder", "Ctrl O", App::open_configuration);
    describe(&folder, "Opens the folder of the configuration");
    folder.set_sensitive(has_place);
    let keys = format!("Ctrl {}", number(Page::Storage));
    add('e', "delete", "Clean up", &keys, |app| app.go(Page::Storage));
    add('f', "settings", "Settings", "Ctrl ,", |app| app.go(Page::Settings));
    let whole = module(&Head::new("sparkles", "Shortcuts"), &grid);
    whole.set_vexpand(false);
    whole
}

/// One line about what is wrong with the computer, or nothing on a good day.
fn health(app: &App, first: Need) -> Option<gtk::Box> {
    let data = app.data.borrow();
    let mut wrong = Vec::new();
    if let failed @ [_, ..] = &data.health.failed[..] {
        wrong.push(format!("{} failed: {}", words::count(failed.len(), "service"), failed.join(", ")));
    }
    if let Some(boot) = data.health.boot {
        wrong.push(format!("Only {} left on /boot, too little for one more kernel", words::size(boot.left)));
    }
    if data.needs_restart && first != Need::Restart {
        wrong.push("The kernel from before the last update still runs".into());
    }
    if wrong.is_empty() {
        return None;
    }
    let row = line(28.0);
    row.add_css_class("module");
    row.add_css_class("wrong");
    for text in wrong {
        let part = line(10.0);
        let words = label(&text, &[]);
        whole_on_hover(&words);
        part.append(&icon("alert"));
        part.append(&words);
        row.append(&part);
    }
    Some(row)
}
