//! How the panes of a page stand. The page fills the window: its head stands still, and the panes share the rest as a
//! map of letters says for each width. Without room for all of them side by side, some become tabs.

use std::{cell::RefCell, rc::Rc};

use gtk::prelude::*;

use super::{
    App,
    mosaic::{Mosaic, Plan, place},
    page::Page,
    pane::Pane,
    style,
    widgets::{column, label, line, scrolled, set_text},
};

/// The row of tabs in a map.
const TABS: char = '=';

/// The panes of a page. When the window gets another width, the same widgets stand somewhere else.
///
/// ```text
/// Plan { from: 700.0, map: &["SSPPP", "ccPPP"] }    S and P take the room that is left, c is as tall as it needs
/// Plan { from: 0.0, map: &["=", "*"] }              tabs, and below them the pane that is chosen
/// ```
///
/// A page that makes one of its panes larger has other maps for that, see `rearrange`.
pub struct Arrangement {
    /// Only a window that is too low for the least height of all panes scrolls as a whole.
    scroller: gtk::ScrolledWindow,
    whole: gtk::Box,
    mosaic: Mosaic,
    app: Rc<App>,
    page: Page,
    /// The first map with tabs.
    folded: Option<&'static Plan>,
    tabs: gtk::Box,
    buttons: RefCell<Vec<Tab>>,
}

struct Tab {
    letter: char,
    button: gtk::ToggleButton,
    name: gtk::Label,
}

impl Arrangement {
    pub fn new(app: &Rc<App>, page: Page, plans: &'static [Plan]) -> Self {
        let (whole, mosaic, tabs) = (column(style::GAP), Mosaic::new(plans, style::GAP), line(4.0));
        whole.add_css_class("page");
        tabs.add_css_class("tabs");
        tabs.set_homogeneous(true);
        mosaic.set_vexpand(true);
        whole.append(&mosaic);
        let folded = plans.iter().find(|plan| place(plan.map, '*').is_some());
        if folded.is_some() {
            mosaic.put(TABS, &tabs);
        }
        Self {
            scroller: scrolled(&whole),
            whole,
            mosaic,
            app: Rc::clone(app),
            page,
            folded,
            tabs,
            buttons: RefCell::default(),
        }
    }

    pub fn widget(&self) -> gtk::Widget {
        self.scroller.clone().upcast()
    }

    /// What stands above the panes.
    pub fn set_head(&self, head: &impl IsA<gtk::Widget>) {
        self.whole.prepend(head);
    }

    /// Takes other maps, and moves the panes to their new places. Which of them are tabs stays the same.
    pub fn rearrange(&self, plans: &'static [Plan]) {
        self.mosaic.rearrange(plans);
    }

    /// Puts a pane where the maps have this small letter. The keyboard goes through the panes in the order in which
    /// they came, and so do the tabs.
    pub fn put(&self, letter: char, name: &str, pane: &Pane) {
        self.mosaic.put(letter, pane);
        if self.folded.is_none_or(|plan| place(plan.map, letter).is_some()) {
            return;
        }
        let words = label(name, &[]);
        words.set_xalign(0.5);
        let button = gtk::ToggleButton::builder().child(&words).build();
        pane.bind_property("visible", &button, "visible").sync_create().build();
        let mut buttons = self.buttons.borrow_mut();
        button.set_group(buttons.first().map(|first| &first.button));
        let last = self.app.choices.borrow().tabs.get(&self.page).copied();
        if buttons.is_empty() || last == Some(letter) {
            button.set_active(true);
            self.mosaic.choose(letter);
        }
        let (app, page, mosaic) = (Rc::clone(&self.app), self.page, self.mosaic.downgrade());
        button.connect_toggled(move |button| {
            if button.is_active()
                && let Some(mosaic) = mosaic.upgrade()
            {
                app.choices.borrow_mut().tabs.insert(page, letter);
                mosaic.choose(letter);
            }
        });
        self.tabs.append(&button);
        buttons.push(Tab { letter, button, name: words });
    }

    /// Gives a tab another name, for a pane that is not always about the same thing.
    pub fn rename(&self, letter: char, name: &str) {
        if let Some(tab) = self.buttons.borrow().iter().find(|tab| tab.letter == letter) {
            set_text(&tab.name, name);
        }
    }

    /// Brings a pane into view that can be behind a tab.
    pub fn open(&self, letter: char) {
        let buttons = self.buttons.borrow();
        let button = buttons.iter().find(|tab| tab.letter == letter).map(|tab| tab.button.clone());
        drop(buttons);
        if let Some(button) = button {
            button.set_active(true);
        }
    }
}
