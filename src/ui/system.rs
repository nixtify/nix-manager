//! The switches of the configuration, by the categories of the files that they stand in. Nothing is written before a
//! build, and that takes what is chosen on the page Programs as well.

mod rows;

use std::{cell::RefCell, rc::Rc};

use gtk::{Align, prelude::*};

use super::{
    App,
    bar::{Action, Bar},
    halves::{Halves, Side},
    head::Head,
    page::{Living, Page, What},
    pane::{Pane, Soft},
    start::{self, Start},
    style,
    updates::nowhere,
    widgets::{Slot, column, empty, waiting},
};
use crate::{
    engine::{
        marked::Proposal,
        splash,
        switches::{Value, Values},
    },
    view::system::{Group, Known, halves},
};
use rows::Rows;

/// How wide the page has to be for two columns.
const TWO: f32 = 760.0;
/// How to get a first file.
const START: start::Words = start::Words {
    title: "One file, then its settings are switches here",
    text: "Whatever the file sets to true or false, to a text or to a list of texts can be switched here, and nothing \
           else of your configuration. Do you have a file with such settings already? Then write only the first line at \
           its top.",
    file: "A file with switches",
    make: "Make the file",
    end: "The switches are here as soon as both are there",
    shows_text: true,
};

pub struct System {
    app: Rc<App>,
    widget: gtk::Box,
    head: Head,
    missing: Slot<Option<Missing>>,
    first: Pane,
    start: Start,
    scroller: Soft,
    panes: Halves,
    groups: RefCell<Vec<Group>>,
    rows: RefCell<Vec<Rows>>,
}

/// Why there is nothing to switch.
#[derive(Clone, Debug, PartialEq)]
enum Missing {
    /// Nobody knows yet.
    Reading,
    Configuration,
    File(Proposal),
    /// There are files, and this is why they are of no use.
    Switches(String, String),
}

impl System {
    pub fn new(app: &Rc<App>) -> Self {
        let (widget, head, missing) = (column(style::GAP), Head::new(), Slot::new());
        widget.add_css_class("page");
        missing.place.set_valign(Align::Center);
        missing.place.set_vexpand(true);
        let (first, start) = (Pane::new("Switches"), Start::new(app, START));
        first.set_content(&start.widget);
        first.set_vexpand(true);
        first.set_valign(Align::Start);
        let panes = Halves::new(TWO);
        let scroller = Soft::around(&panes);
        widget.append(&head.widget);
        widget.append(&missing.place);
        widget.append(&first);
        widget.append(&scroller);
        let (groups, rows) = (RefCell::default(), RefCell::default());
        Self { app: Rc::clone(app), widget, head, missing, first, start, scroller, panes, groups, rows }
    }

    fn missing(&self) -> Option<Missing> {
        let data = self.app.data.borrow();
        let switches = &data.switches;
        match &switches.start {
            _ if !data.is_loaded => Some(Missing::Reading),
            _ if data.place.is_none() => Some(Missing::Configuration),
            Some(proposal) => Some(Missing::File(proposal.clone())),
            None if !switches.list.is_empty() => None,
            None => {
                let names: Vec<&str> = switches.files.iter().map(|file| file.name.as_str()).collect();
                let text =
                    "Only what is set to true or false, to a text or to a list of texts can be switched.";
                let nothing = (format!("Nothing to switch in {}", names.join(" and ")), text.to_string());
                let problem = switches.files.iter().find_map(|file| file.problem.as_ref());
                let (title, text) =
                    problem.map_or(nothing, |problem| (problem.title.clone(), problem.text()));
                Some(Missing::Switches(title, text))
            }
        }
    }

    fn show_missing(&self, missing: Option<Missing>) {
        let proposal = match &missing {
            Some(Missing::File(proposal)) => Some(proposal),
            _ => None,
        };
        self.first.set_visible(proposal.is_some());
        self.missing.place.set_visible(missing.is_some() && proposal.is_none());
        self.scroller.set_visible(missing.is_none());
        if let Some(proposal) = proposal {
            self.start.show(proposal);
        }
        self.missing.show(missing, |place, missing| match missing {
            Some(Missing::Reading) => place.append(&waiting("Reading your configuration")),
            Some(Missing::Configuration) => place.append(&nowhere(&self.app)),
            Some(Missing::Switches(title, text)) => place.append(&empty("switches", title, text)),
            Some(Missing::File(_)) | None => {}
        });
    }

    /// Builds the panes anew, but only if there are other things to choose from.
    fn arrange(&self, groups: Vec<Group>) {
        if *self.groups.borrow() == groups {
            return;
        }
        self.panes.clear();
        let left = halves(&groups);
        let rows: Vec<Rows> = groups.iter().map(|group| Rows::new(&self.app, group)).collect();
        for (at, rows) in rows.iter().enumerate() {
            self.panes.add(if at < left { Side::Left } else { Side::Right }, &rows.pane);
        }
        self.rows.replace(rows);
        self.groups.replace(groups);
    }
}

impl Living for System {
    fn widget(&self) -> gtk::Widget {
        self.widget.clone().upcast()
    }

    fn update(&self, _: What) {
        let missing = self.missing();
        let has_switches = missing.is_none();
        self.show_missing(missing);
        let (switches, values) = (self.app.data.borrow().switches.clone(), chosen(&self.app));
        let known = Known { switches: &switches, values: &values };
        self.arrange(if has_switches { known.groups(splash::is_there()) } else { Vec::new() });
        self.rows.borrow().iter().for_each(|rows| rows.update(&known));
        match known.count() {
            _ if !has_switches => self.head.show("System", ""),
            (_, 0) => self.head.show("System", "Nothing changes before you rebuild"),
            (on, all) => {
                let title = format!("{on} of {all} switches are on");
                self.head.show(&title, "Nothing changes before you rebuild");
            }
        }
    }

    fn bar(&self) -> Bar {
        let missing = self.missing();
        let data = self.app.data.borrow();
        let (app, switches) = (&self.app, &data.switches);
        if let Some(problem) = switches.files.iter().find_map(|file| file.problem.as_ref()) {
            // Nothing can be written before that is right again.
            let opening = Rc::clone(app);
            let open = Action::new("folder", "Open", move || opening.open_configuration());
            let hint = "Opens the folder of your configuration (Ctrl+O)";
            return Bar::new(&problem.title, problem.text()).action(open.hint(hint));
        }
        if missing.is_some() {
            return Bar::default();
        }
        if let Some(bar) = app.draft_bar(Page::System) {
            return bar;
        }
        if !switches.has_module {
            let text = "What your system uses, and what else can be chosen, is known with programs.nix-manager.enable";
            return Bar::new("Nothing chosen here", text);
        }
        if switches.is_new() {
            let building = Rc::clone(app);
            let build = Action::new("box", "Rebuild", move || building.build_again());
            let text =
                "Your system does not know all of these files yet. After that, everything can be chosen here";
            return Bar::new("Rebuild once", text).action(build.best().ready(!app.is_working()));
        }
        Bar::new("Nothing to build", "Your system has everything that is chosen here")
    }

    fn shown(&self, is_shown: bool) {
        // Somebody may have changed a file in the meantime.
        if is_shown && self.app.data.borrow().is_loaded {
            self.app.load(false);
        }
    }
}

/// Everything as it would be after the next build.
fn chosen(app: &App) -> Values {
    let mut values = app.data.borrow().switches.values();
    values.extend(app.choices.borrow().draft.now().switches.clone());
    values
}

/// Takes another value into the draft, and whatever has to change with it.
fn choose(app: &Rc<App>, key: &str, value: Value) {
    let values = chosen(app);
    let (values, note) = Known { switches: &app.data.borrow().switches, values: &values }.choose(key, value);
    if note.is_empty() {
        app.hush()
    } else {
        app.tell(note, false)
    }
    app.want(|wanted| wanted.switches = values);
}
