//! The settings of programs that several computers share: which folders, what has changed in them, and bringing both sides
//! together.

mod earlier;
mod folder;
mod folders;
mod footer;
mod known;
mod loading;
mod look;
mod offer;
mod orders;
mod paper;
mod questions;

use std::rc::Rc;

use gtk::{glib, prelude::*};

use super::{
    App,
    arrangement::Arrangement,
    bar::Bar,
    head::Head,
    mosaic::Plan,
    page::{Living, Page, What},
    widgets::{column, label, line, set_text, spinner},
    words,
};
use crate::engine::{dots::Order, pull::Commit};
use earlier::Earlier;
use folder::FolderPane;
use folders::Folders;
pub use known::{Choice, Known};

/// All folders, the chosen one and its earlier versions. The rows have fixed shares of the height, so that nothing moves
/// when somebody chooses another folder.
const PLANS: [Plan; 2] = [
    Plan { from: 700.0, map: &["AAAAACCCCCCCC 3", "AAAAAEEEEEEEE 1"] },
    Plan { from: 0.0, map: &["=", "*"] },
];
/// Seconds after which an open page looks again.
const AGAIN: u32 = 60;
/// Letters of "Yesterday, 20:30", so that what comes after it stands below each other.
const MOMENT: i32 = 16;

pub struct DotsPage {
    app: Rc<App>,
    panes: Rc<Arrangement>,
    head: Head,
    automatic: Automatic,
    folders: Folders,
    folder: FolderPane,
    earlier: Earlier,
}

impl DotsPage {
    pub fn new(app: &Rc<App>) -> Self {
        let panes = Rc::new(Arrangement::new(app, Page::Dots, &PLANS));
        let opening = Rc::downgrade(&panes);
        let open = move || {
            if let Some(panes) = opening.upgrade() {
                panes.open('c');
            }
        };
        let (folders, folder) = (Folders::new(app, open.clone()), FolderPane::new(app));
        let (earlier, automatic) = (Earlier::new(app, open), Automatic::new(app));
        let head = Head::new().with(&automatic.widget);
        panes.set_head(&head.widget);
        panes.put('a', "Folders", &folders.pane);
        panes.put('c', "Folder", &folder.pane);
        panes.put('e', "Earlier", &earlier.pane);
        watch(app, &panes.widget());
        Self { app: Rc::clone(app), panes, head, automatic, folders, folder, earlier }
    }
}

impl Living for DotsPage {
    fn widget(&self) -> gtk::Widget {
        self.panes.widget()
    }

    fn update(&self, what: What) {
        self.head.show("Dots", &note(&self.app.dots.borrow()));
        self.automatic.update(&self.app);
        self.folders.update(&self.app);
        self.folder.update(what);
        self.earlier.update(&self.app);
        let folder = self.app.choices.borrow().dots.folder.clone();
        self.panes.rename('c', &folder.map_or("Folder".into(), |name| name.to_string_lossy().into_owned()));
    }

    fn bar(&self) -> Bar {
        footer::bar(&self.app)
    }

    fn back(&self) -> bool {
        let (folder, version) = {
            let choice = &self.app.choices.borrow().dots;
            (choice.folder.clone(), choice.version.clone())
        };
        // Below the folder is what the page says about signing in.
        let is_covering = folder.is_some() && self.app.dots.borrow().needs_login();
        match version {
            Some(_) => self.app.choose_dots(folder, None),
            None if is_covering => self.app.choose_dots(None, None),
            None => return false,
        }
        true
    }
}

/// Whose repository this is: "Signed in as demo, private repository".
fn note(known: &Known) -> String {
    let Some(server) = &known.server else { return String::new() };
    if known.needs_login() {
        return "Not signed in to GitHub".into();
    }
    let kind = match known.login.is_private {
        Some(true) => ", private repository",
        Some(false) => ", everybody can read this repository",
        None => "",
    };
    match &known.login.account {
        Some(account) => format!("Signed in as {account}{kind}"),
        None if server.host.is_empty() => format!("The server is {}", server.name),
        None => format!("{} on {}", server.name, server.host),
    }
}

/// The switch for the sync that `dots` does by itself.
struct Automatic {
    widget: gtk::Box,
    note: gtk::Label,
    switch: gtk::Switch,
}

impl Automatic {
    fn new(app: &Rc<App>) -> Self {
        let (widget, words) = (line(12.0), column(2.0));
        let (title, note) = (label("Automatic sync", &["dim"]), label("", &["caption", "bad"]));
        words.set_valign(gtk::Align::Center);
        for part in [&title, &note] {
            part.set_xalign(1.0);
            words.append(part);
        }
        let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
        switch.update_property(&[gtk::accessible::Property::Label("Automatic sync")]);
        switch.set_tooltip_text(Some("Gets and sends the dots every few minutes"));
        let switching = Rc::clone(app);
        switch.connect_active_notify(move |switch| {
            let is_on = switching.dots.borrow().state.as_ref().map(|state| state.is_automatic);
            if is_on.is_some_and(|is_on| is_on != switch.is_active()) {
                switching.obey(Order::Automatic(switch.is_active()));
            }
        });
        widget.append(&words);
        widget.append(&switch);
        Self { widget, note, switch }
    }

    fn update(&self, app: &App) {
        let known = app.dots.borrow();
        let state = known.state.clone();
        let gave_up = known.gave_up;
        drop(known);
        self.switch.set_sensitive(state.is_some() && !app.is_working());
        if let Some(state) = state.filter(|_| !app.is_working()) {
            self.switch.set_active(state.is_automatic);
        }
        let note = gave_up.map(|time| format!("It stopped at a conflict {}", words::ago(time)));
        set_text(&self.note, &note.unwrap_or_default());
        self.note.set_visible(gave_up.is_some());
    }
}

/// Keeps the page in line with the files, but only while somebody can see it.
fn watch(app: &Rc<App>, page: &gtk::Widget) {
    let looking = Rc::downgrade(app);
    let look = move || looking.upgrade().inspect(|app| app.visit_dots()).is_some();
    let looking = look.clone();
    page.connect_map(move |page| {
        looking();
        let (page, looking) = (page.downgrade(), looking.clone());
        glib::timeout_add_seconds_local(AGAIN, move || {
            let is_seen = page.upgrade().is_some_and(|page| page.is_mapped());
            if is_seen && looking() { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    });
    // Somebody who has changed a file in another window comes back to this one to send it.
    page.connect_realize(move |page| {
        let (page, looking) = (page.downgrade(), look.clone());
        let window = page.upgrade().and_then(|page| page.root()).and_downcast::<gtk::Window>();
        if let Some(window) = window {
            window.connect_is_active_notify(move |window| {
                if window.is_active() && page.upgrade().is_some_and(|page| page.is_mapped()) {
                    looking();
                }
            });
        }
    });
}

/// "this computer", the name of another one, or what a commit says that was made by hand.
fn who(commit: &Commit, own: &str) -> String {
    match commit.computer() {
        Some(computer) if computer == own => "this computer".into(),
        Some(computer) => computer.into(),
        None => commit.title.clone(),
    }
}

/// Says what the program is waiting for.
fn waiting(text: &str) -> gtk::Widget {
    let row = line(10.0);
    row.set_halign(gtk::Align::Center);
    row.append(&spinner());
    row.append(&label(text, &["dim"]));
    row.upcast()
}
