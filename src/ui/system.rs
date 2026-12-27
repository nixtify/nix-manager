//! The switches of the configuration: the desktop, how the computer starts, and what else is in the system. Nothing is
//! written before a build, and that takes what is chosen on the page Programs as well.

mod rows;

use std::rc::Rc;

use gtk::{Align, prelude::*};

use super::{
    App,
    arrangement::Arrangement,
    bar::Bar,
    head::Head,
    mosaic::Plan,
    page::{Living, Page, What},
    updates::nowhere,
    widgets::{Slot, empty, waiting},
};
use crate::engine::{
    splash,
    switches::{self, Value, Values},
};
use crate::view::system::Known;
pub use crate::view::system::{needs, says, sentences, title};
use rows::Rows;

/// The desktop and the start on the left, everything else beside them. M is there if there is nothing to choose.
const PLANS: [Plan; 2] =
    [Plan { from: 760.0, map: &["MM", "dF", "SF"] }, Plan { from: 0.0, map: &["M", "=", "*"] }];

pub struct System {
    app: Rc<App>,
    panes: Arrangement,
    head: Head,
    desktop: Rows,
    start: Rows,
    features: Rows,
    missing: Slot<Option<Missing>>,
}

/// Why there is nothing to choose.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Missing {
    /// Nobody knows yet.
    Reading,
    Configuration,
    Switches,
}

impl System {
    pub fn new(app: &Rc<App>) -> Self {
        let (panes, head) = (Arrangement::new(app, Page::System, &PLANS), Head::new());
        let [desktop, start, features] = ["Desktop", "Start", "Features"].map(|name| Rows::new(app, name));
        // Their frames end below the last row, or at the bar if there are more.
        for rows in [&desktop, &start, &features] {
            rows.pane.set_valign(Align::Start);
        }
        let missing = Slot::new();
        missing.place.set_valign(Align::Center);
        panes.set_head(&head.widget);
        panes.put_only('m', &missing.place);
        panes.put('d', "Desktop", &desktop.pane);
        panes.put('s', "Start", &start.pane);
        panes.put('f', "Features", &features.pane);
        Self { app: Rc::clone(app), panes, head, desktop, start, features, missing }
    }

    fn missing(&self) -> Option<Missing> {
        let data = self.app.data.borrow();
        match () {
            () if !data.is_loaded => Some(Missing::Reading),
            () if data.place.is_none() => Some(Missing::Configuration),
            () if data.catalog.is_none() || data.switches.is_empty() => Some(Missing::Switches),
            () => None,
        }
    }

    fn show_missing(&self, missing: Option<Missing>) {
        self.missing.place.set_visible(missing.is_some());
        self.missing.show(missing, |place, missing| match missing {
            Some(Missing::Reading) => place.append(&waiting("Reading your configuration")),
            Some(Missing::Configuration) => place.append(&nowhere(&self.app)),
            Some(Missing::Switches) => place.append(&empty(
                "switches",
                "This configuration has no switches",
                "They come from features.nix, in configurations that use nxctl.",
            )),
            None => {}
        });
    }
}

impl Living for System {
    fn widget(&self) -> gtk::Widget {
        self.panes.widget()
    }

    fn update(&self, _: What) {
        let missing = self.missing();
        self.show_missing(missing);
        let catalog = self.app.data.borrow().catalog.clone().unwrap_or_default();
        let values = chosen(&self.app);
        let known = Known { catalog: &catalog, values: &values };
        let groups = match missing {
            Some(_) => Default::default(),
            None => [known.desktop(), known.start(splash::is_there()), known.features()],
        };
        for (rows, groups) in [&self.desktop, &self.start, &self.features].into_iter().zip(groups) {
            rows.update(groups, &known);
        }
        match (missing, known.count()) {
            (Some(_), _) | (None, (_, 0)) => self.head.show("System", ""),
            (None, (on, all)) => {
                self.head
                    .show(&format!("{on} of {all} features are on"), "Nothing changes before you rebuild");
            }
        }
    }

    fn bar(&self) -> Bar {
        if self.missing().is_some() {
            return Bar::default();
        }
        let rest = || Bar::new("Nothing to build", "Your system has everything that is chosen here");
        self.app.draft_bar(Page::System).unwrap_or_else(rest)
    }
}

/// Everything as it would be after the next build.
fn chosen(app: &App) -> Values {
    let mut values = app.data.borrow().switches.clone();
    values.extend(app.choices.borrow().draft.now().switches.clone());
    values
}

/// Takes another value into the draft, and whatever has to change with it.
fn choose(app: &Rc<App>, key: &str, value: Value) {
    let mut values = chosen(app);
    values.insert(key.into(), value);
    let notes = switches::settle(&mut values);
    if notes.is_empty() {
        app.hush()
    } else {
        app.tell(notes.join(". "), false)
    }
    app.want(|wanted| wanted.switches = values);
}
