//! How the panes of a page stand. The page fills the window: its head stands still, and the panes share the rest as a
//! map of letters says for each width. Without room for all of them side by side, some become tabs.

use std::{cell::RefCell, rc::Rc};

use gtk::{glib, prelude::*};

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
    /// The first map with tabs.
    folded: Option<&'static Plan>,
    tabs: Rc<Tabs>,
}

struct Tabs {
    app: Rc<App>,
    page: Page,
    widget: gtk::Box,
    mosaic: glib::WeakRef<Mosaic>,
    buttons: RefCell<Vec<Tab>>,
}

struct Tab {
    letter: char,
    button: gtk::ToggleButton,
    name: gtk::Label,
}

impl Arrangement {
    pub fn new(app: &Rc<App>, page: Page, plans: &'static [Plan]) -> Self {
        let (whole, mosaic) = (column(style::GAP), Mosaic::new(plans, style::GAP));
        whole.add_css_class("page");
        let widget = line(4.0);
        widget.add_css_class("tabs");
        widget.set_homogeneous(true);
        mosaic.set_vexpand(true);
        whole.append(&mosaic);
        let folded = plans.iter().find(|plan| place(plan.map, '*').is_some());
        if folded.is_some() {
            mosaic.put(TABS, &widget);
        }
        let (app, buttons) = (Rc::clone(app), RefCell::default());
        let tabs = Rc::new(Tabs { app, page, widget, mosaic: mosaic.downgrade(), buttons });
        Self { scroller: scrolled(&whole), whole, mosaic, folded, tabs }
    }

    pub fn widget(&self) -> gtk::Widget {
        self.scroller.clone().upcast()
    }

    /// What stands above the panes.
    pub fn set_head(&self, head: &impl IsA<gtk::Widget>) {
        self.whole.prepend(head);
    }

    /// Shows the tab that `Choices::tabs` names, for pages that open one themselves.
    pub fn follow(&self) {
        self.tabs.settle();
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
        self.tabs.add(letter, name, pane);
    }

    /// Gives a tab another name, for a pane that is not always about the same thing.
    pub fn rename(&self, letter: char, name: &str) {
        if let Some(tab) = self.tabs.buttons.borrow().iter().find(|tab| tab.letter == letter) {
            set_text(&tab.name, name);
        }
    }

    /// Brings a pane into view that can be behind a tab, and says whether it was another tab before.
    pub fn open(&self, letter: char) -> bool {
        self.tabs.choose(letter)
    }

    /// Whether there is only room for one pane at a time.
    pub fn is_folded(&self) -> bool {
        self.tabs.widget.is_mapped()
    }

    /// The same as `put` for something that is never a tab. Where a map has no place for it, it is not there.
    pub fn put_only(&self, letter: char, part: &impl IsA<gtk::Widget>) {
        self.mosaic.put(letter, part);
    }
}

impl Tabs {
    fn add(self: &Rc<Self>, letter: char, name: &str, pane: &Pane) {
        let words = label(name, &[]);
        words.set_xalign(0.5);
        let button = gtk::ToggleButton::builder().child(&words).build();
        button.set_group(self.buttons.borrow().first().map(|first| &first.button));
        let chosen = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(tabs) = chosen.upgrade() {
                tabs.choose(letter);
            }
        });
        pane.bind_property("visible", &button, "visible").sync_create().build();
        let seen = Rc::downgrade(self);
        pane.connect_visible_notify(move |_| seen.upgrade().into_iter().for_each(|tabs| tabs.settle()));
        self.widget.append(&button);
        self.buttons.borrow_mut().push(Tab { letter, button, name: words });
        self.settle();
    }

    /// Shows the pane that somebody has chosen, or the first one for as long as that is not there.
    fn settle(&self) {
        let last = self.app.choices.borrow().tabs.get(&self.page).copied();
        let buttons = self.buttons.borrow();
        let there = || buttons.iter().filter(|tab| tab.button.get_visible());
        let Some(tab) = there().find(|tab| Some(tab.letter) == last).or(there().next()) else { return };
        tab.button.set_active(true);
        if let Some(mosaic) = self.mosaic.upgrade() {
            mosaic.choose(tab.letter);
        }
    }

    /// Shows this pane, and says whether it was another one before.
    fn choose(&self, letter: char) -> bool {
        let was_seen = self.buttons.borrow().iter().any(|tab| tab.letter == letter && tab.button.is_active());
        self.app.choices.borrow_mut().tabs.insert(self.page, letter);
        self.settle();
        !was_seen
    }
}
