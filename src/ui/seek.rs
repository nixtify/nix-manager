//! The search of a list: a line at the top of its pane, as flat as in a terminal.

use std::rc::Rc;

use gtk::{gdk, glib, prelude::*};

use super::{
    App,
    widgets::{icon, line},
};

/// Every list that somebody can search has the same one. It is found by the window, so that Ctrl+F and "/" lead to it on
/// every page, and Esc empties it before it closes anything.
pub struct Seek {
    pub widget: gtk::Box,
    entry: gtk::Entry,
}

impl Seek {
    /// `words` say what there is to find, like "Find a package".
    pub fn new(words: &str, changed: impl Fn(&str) + 'static) -> Self {
        let widget = line(10.0);
        widget.add_css_class("seek");
        widget.append(&icon("search"));
        let entry = gtk::Entry::builder().placeholder_text(words).hexpand(true).build();
        entry.update_property(&[gtk::accessible::Property::Label(words)]);
        entry.connect_changed(move |entry| changed(&entry.text()));
        // A page that is written anew gives the keyboard back, and GTK then selects what is there. The next letter
        // would replace it.
        entry.connect_map(|entry| {
            let entry = entry.downgrade();
            glib::idle_add_local_once(move || {
                if let Some(entry) = entry.upgrade().filter(|entry| !entry.text().is_empty()) {
                    entry.set_position(-1);
                }
            });
        });
        widget.append(&entry);
        Self { widget, entry }
    }

    /// Runs when somebody is done with typing and wants to go on with what was found.
    pub fn when_done(&self, go: impl Fn() + 'static) {
        let go = Rc::new(go);
        let entered = Rc::clone(&go);
        self.entry.connect_activate(move |_| entered());
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            if matches!(key, gdk::Key::Down | gdk::Key::KP_Down) {
                go();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.entry.add_controller(keys);
    }

    /// Says something else about what there is to find.
    pub fn name(&self, words: &str) {
        if self.entry.placeholder_text().as_deref() != Some(words) {
            self.entry.set_placeholder_text(Some(words));
        }
    }

    /// Shows what was typed before. Nothing happens while somebody types just that.
    pub fn set(&self, text: &str) {
        if self.entry.text() != text {
            self.entry.set_text(text);
            self.entry.set_position(-1);
        }
    }
}

impl App {
    /// Puts the keyboard into the search of the page, if there is one.
    pub(super) fn seek(&self) -> bool {
        self.seen_search().is_some_and(|entry| entry.grab_focus())
    }

    /// Shows everything again, and says whether something was hidden.
    pub(super) fn stop_seeking(&self) -> bool {
        let search = self.seen_search().filter(|entry| !entry.text().is_empty());
        search.inspect(|entry| entry.set_text("")).is_some()
    }

    fn seen_search(&self) -> Option<gtk::Entry> {
        fn find(widget: &gtk::Widget) -> Option<gtk::Entry> {
            if !widget.is_mapped() {
                return None;
            }
            if widget.has_css_class("seek") {
                return widget.last_child().and_downcast();
            }
            std::iter::successors(widget.first_child(), WidgetExt::next_sibling)
                .find_map(|child| find(&child))
        }
        let page = self.view.borrow().as_ref().and_then(|view| view.pages.stack.visible_child());
        find(&page?)
    }
}
