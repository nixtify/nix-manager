//! What people do often, each with its keys.

use std::rc::Rc;

use gtk::{gio, glib, pango::EllipsizeMode, prelude::*};

use super::{
    super::{
        App,
        mosaic::{Mosaic, Plan},
        page::Page,
        widgets::{card, describe, icon, label, line, titled},
    },
    module::is_console,
};
use crate::engine::switches::Values;

const FRAMED: [Plan; 2] = [
    Plan { from: 520.0, map: &["ab", "cd", "ef"] },
    Plan { from: 0.0, map: &["a", "b", "c", "d", "e", "f"] },
];
/// The same without a frame. One row has no room for the way to the generations, which stand right above it.
const PLAIN: [Plan; 4] = [
    Plan { from: 1180.0, map: &["abcdf"] },
    Plan { from: 700.0, map: &["abc", "dfe"] },
    Plan { from: 400.0, map: &["ab", "cd", "fe"] },
    Plan { from: 0.0, map: &["a", "b", "c", "d", "f", "e"] },
];

pub struct Shortcuts {
    pub widget: gtk::Widget,
    build: gtk::Button,
    check: gtk::Button,
    folder: gtk::Button,
}

impl Shortcuts {
    pub fn new(app: &Rc<App>) -> Self {
        let grid = if is_console() { Mosaic::new(&FRAMED, 4.0) } else { Mosaic::new(&PLAIN, 8.0) };
        let add = |letter: char, symbol: &str, name: &str, keys: &str, action: fn(&Rc<App>)| {
            let inside = line(10.0);
            let words = label(name, if is_console() { &["mono"] } else { &[] });
            words.set_hexpand(true);
            let keys = label(keys, &["keys"]);
            keys.set_ellipsize(EllipsizeMode::None);
            inside.append(&icon(symbol));
            inside.append(&words);
            inside.append(&keys);
            let button = gtk::Button::builder().child(&inside).css_classes(["shortcut"]).build();
            let app = Rc::clone(app);
            button.connect_clicked(move |_| action(&app));
            grid.put(letter, &button);
            button
        };
        let page = |page: Page| {
            let number = Page::ALL.iter().position(|one| *one == page).unwrap_or_default() + 1;
            format!("Ctrl {number}")
        };
        let build = add('a', "play", "Rebuild", "Ctrl B", App::build_again);
        describe(&build, "Builds what the configuration says, without updates");
        let check = add('b', "refresh", "Check for updates", "Ctrl R", App::check);
        add('c', "search", "Search programs", "Ctrl F", App::search_programs);
        let folder = add('d', "folder", "Open the folder", "Ctrl O", App::open_configuration);
        describe(&folder, "Opens the folder of the configuration");
        let back = add('e', "restore", "Go back", &page(Page::Generations), |app| app.go(Page::Generations));
        describe(&back, "Choose an older generation");
        add('f', "delete", "Clean up", &page(Page::Storage), |app| app.go(Page::Storage));
        let widget = if is_console() {
            let card = card(0.0);
            card.add_css_class("keyboard");
            card.append(&grid);
            titled("Shortcuts", None, &card)
        } else {
            grid.upcast()
        };
        Self { widget, build, check, folder }
    }

    /// Only what can be done right now can be pressed.
    pub fn update(&self, app: &App) {
        let has_place = app.data.borrow().place.is_some();
        let is_free = has_place && !app.is_working() && !app.busy.checking.get();
        self.build.set_sensitive(is_free);
        self.check.set_sensitive(is_free);
        self.folder.set_sensitive(has_place);
    }
}

impl App {
    /// Builds what the configuration says, without updates.
    pub(in crate::ui) fn build_again(self: &Rc<Self>) {
        self.prepare(Default::default(), Values::new(), Vec::new());
    }

    /// Shows the configuration in the file manager of the desktop.
    pub(in crate::ui) fn open_configuration(self: &Rc<Self>) {
        let Some(place) = self.data.borrow().place.clone() else { return };
        let come_back = self.step_aside();
        let app = Rc::clone(self);
        let folder = gio::File::for_path(place.folder);
        let then = move |result: Result<(), glib::Error>| {
            if let Err(error) = result {
                come_back();
                app.tell(format!("Cannot open the folder: {error}"), true);
            }
            // The folder is what somebody wants to see now, so the panel stays away.
        };
        gtk::FileLauncher::new(Some(&folder)).launch(gtk::Window::NONE, gio::Cancellable::NONE, then);
    }
}
