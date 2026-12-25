//! How the system is doing, in one look. The page is made of modules that stand on their own, and a map for each style
//! and width says where they are. All of them are made once, and only what they say changes.

mod configuration;
mod generations;
mod health;
mod identity;
mod module;
mod news;
mod shortcuts;
mod store;

use std::{
    cell::{Cell, OnceCell},
    rc::Rc,
    time::Duration,
};

use gtk::{glib, prelude::*};

use super::{
    App,
    bar::Bar,
    mosaic::{Mosaic, Plan},
    narrow,
    page::{Living, Page, What},
    performance,
    pulse::Live,
    widgets::{background, column, scrolled},
};
use crate::engine::{check::now, facts::Facts};
use configuration::Configuration;
use generations::Generations;
use health::Health;
use identity::Identity;
use module::{is_console, way};
use news::News;
use shortcuts::Shortcuts;
use store::Store;

/// Where the modules are: i(dentity), c(pu), m(emory), x (graphics card), v(ram), d(isk), h(ealth), u(pdates), s(tore),
/// g(enerations), f(older of the configuration), k(eys). Health is only there when something is wrong.
///
/// The side panel begins with what matters most, and leaves out what its bar and its other pages have as well: all of it
/// has to fit on a monitor with 1080 lines.
const CONSOLE: [Plan; 7] = [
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
    Plan { from: 340.0, map: &["uu", "hh", "cm", "xv", "dd", "sg", "ii"] },
    Plan { from: 0.0, map: &["u", "h", "c", "m", "x", "v", "d", "s", "g", "i", "f", "k"] },
];
/// The same for a computer whose graphics card says nothing.
const CONSOLE_PLAIN: [Plan; 5] = [
    Plan {
        from: 1180.0,
        map: &["iiiiiicccmmm", "iiiiiidddddd", "hhhhhhhhhhhh", "uuuussssgggg", "ffffffffkkkk"],
    },
    Plan { from: 860.0, map: &["iiiicc", "iiiimm", "iiiidd", "hhhhhh", "uussgg", "fffkkk"] },
    Plan { from: 480.0, map: &["ii", "cm", "dd", "hh", "us", "gg", "ff", "kk"] },
    Plan { from: 340.0, map: &["uu", "hh", "cm", "dd", "sg", "ii"] },
    Plan { from: 0.0, map: &["u", "h", "c", "m", "d", "s", "g", "i", "f", "k"] },
];
const OPEN: [Plan; 4] = [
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
    Plan { from: 340.0, map: &["uu", "hh", "cm", "xv", "dd", "sg", "ii"] },
    Plan { from: 0.0, map: &["u", "h", "c", "m", "x", "v", "d", "s", "g", "i", "f", "k"] },
];

/// Between the modules.
const GAP: f32 = 16.0;
/// Seconds after which the sizes of the store are weighed again.
const OLD: i64 = 24 * 60 * 60;
/// A disk with less left than this part is nearly full.
const FULL: f64 = 0.05;
/// How often everything is read again that says how long ago something was.
const CLOCK: Duration = Duration::from_secs(30);

/// What stays known while the window is closed.
#[derive(Default)]
pub struct Known {
    facts: OnceCell<Facts>,
    /// The store is weighed once at most, or a store that cannot be read would be asked forever.
    has_weighed: Cell<bool>,
}

pub struct Overview {
    app: Rc<App>,
    scroller: gtk::ScrolledWindow,
    page: Mosaic,
    has_arrived: Cell<bool>,
    identity: Rc<Identity>,
    news: Rc<News>,
    store: Store,
    generations: Generations,
    configuration: Configuration,
    shortcuts: Shortcuts,
    health: Health,
    /// It shows the numbers by itself.
    live: Rc<Live>,
}

impl Overview {
    pub fn new(app: &Rc<App>) -> Self {
        let live = Live::new();
        let plans: &[Plan] = match () {
            () if !is_console() => &OPEN,
            () if live.has_graphics() => &CONSOLE,
            () => &CONSOLE_PLAIN,
        };
        let (content, page) = (column(0.0), Mosaic::new(plans, GAP));
        content.add_css_class("page");
        content.append(&page);
        page.set_vexpand(true);
        let overview = Self {
            app: Rc::clone(app),
            scroller: scrolled(&content),
            page,
            has_arrived: Cell::default(),
            identity: Identity::new(),
            news: News::new(app),
            store: Store::new(app),
            generations: Generations::new(app),
            configuration: Configuration::new(app),
            shortcuts: Shortcuts::new(app),
            health: Health::new(),
            live: Rc::clone(&live),
        };
        // The keyboard goes through them in this order.
        overview.page.put('i', &overview.identity.widget);
        for (letter, gauge) in live.widgets() {
            let (part, opening) = (part(letter), Rc::downgrade(app));
            let open = move || {
                if let Some(app) = opening.upgrade() {
                    app.open_performance(part);
                }
            };
            overview.page.put(letter, &way(&gauge.widget_name(), gauge, open));
        }
        overview.page.put('h', &overview.health.widget);
        for (letter, module) in [
            ('u', &overview.news.module),
            ('s', &overview.store.module),
            ('g', &overview.generations.module),
            ('f', &overview.configuration.module),
        ] {
            overview.page.put(letter, &module.widget);
        }
        overview.page.put('k', &overview.shortcuts.widget);
        let ticking = Rc::downgrade(app);
        repeat(&overview.page, CLOCK, move || {
            if let Some(app) = ticking.upgrade() {
                app.changed_on(&[Page::Overview], What::DATA);
            }
        });
        app.meet();
        overview
    }
}

/// What a click on one of the live numbers shows large.
fn part(letter: char) -> char {
    match letter {
        'x' => performance::GRAPHICS,
        'v' => performance::VIDEO,
        'm' => performance::MEMORY,
        'd' => performance::DISKS,
        _ => performance::PROCESSOR,
    }
}

impl Living for Overview {
    fn widget(&self) -> gtk::Widget {
        self.scroller.clone().upcast()
    }

    fn update(&self, _: What) {
        let app = &self.app;
        let first = Need::first(app);
        self.live.set_growing(narrow());
        self.identity.update(app, app.overview.facts.get());
        self.health.update(app, first);
        self.news.update(app, first);
        self.store.update(app, first);
        self.generations.update(app);
        self.configuration.update(app, first);
        self.shortcuts.update(app);
        app.weigh_once();
    }

    fn bar(&self) -> Bar {
        Bar::default()
    }

    /// The page comes in once for each window. After that it is simply there.
    fn shown(&self, is_shown: bool) {
        if is_shown && !self.has_arrived.replace(true) {
            self.page.arrive();
            self.identity.arrive();
        }
    }
}

impl App {
    /// Finds out what computer this is. That stays the same for as long as the program runs.
    fn meet(self: &Rc<Self>) {
        if self.overview.facts.get().is_some() {
            return;
        }
        let app = Rc::clone(self);
        background(
            || Ok(Facts::read()),
            move |facts| {
                // Without them, the page has empty places.
                let _ = app.overview.facts.set(facts.unwrap_or_default());
                app.changed_on(&[Page::Overview], What::DATA);
            },
        );
    }

    /// The number of packages and the sizes come from the store, which takes a while to read.
    fn weigh_once(self: &Rc<Self>) {
        let is_old = {
            let data = self.data.borrow();
            data.is_loaded && (data.usage.packages == 0 || now() - data.usage.time > OLD)
        };
        if is_old && !self.is_working() && !self.overview.has_weighed.replace(true) {
            self.weigh();
        }
    }
}

/// What waits for somebody. The module that belongs to the most important of it has a mark.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Need {
    Updates,
    Restart,
    Configuration,
    Storage,
}

impl Need {
    fn first(app: &App) -> Option<Self> {
        let data = app.data.borrow();
        let is_full = data.disk.is_some_and(|disk| (disk.left as f64) < disk.size as f64 * FULL);
        let is_behind = data.remote.as_ref().is_some_and(|remote| !remote.waiting.is_empty());
        match () {
            () if app.is_working() || !data.is_loaded => None,
            () if data.place.is_none() => Some(Self::Configuration),
            () if data.prepared.is_some() => Some(Self::Updates),
            () if data.needs_restart => Some(Self::Restart),
            () if is_full => Some(Self::Storage),
            () if !data.news().is_empty() => Some(Self::Updates),
            () if is_behind || data.pending() > 0 => Some(Self::Configuration),
            () => None,
        }
    }
}

/// Shows the whole text to a pointer where there was no room for it.
fn whole_on_hover(label: &gtk::Label) {
    label.set_has_tooltip(true);
    label.connect_query_tooltip(|label, _, _, _, tooltip| {
        tooltip.set_text(Some(&label.text()));
        label.layout().is_ellipsized()
    });
}

/// Does something again and again, but only while somebody can see the widget.
fn repeat(widget: &impl IsA<gtk::Widget>, every: Duration, step: impl Fn() + 'static) {
    let (step, running) = (Rc::new(step), Rc::new(Cell::new(None::<glib::SourceId>)));
    let begins = Rc::clone(&running);
    widget.connect_map(move |_| {
        let step = Rc::clone(&step);
        begins.set(Some(glib::timeout_add_local(every, move || {
            step();
            glib::ControlFlow::Continue
        })));
    });
    widget.connect_unmap(move |_| {
        if let Some(source) = running.take() {
            source.remove();
        }
    });
}
