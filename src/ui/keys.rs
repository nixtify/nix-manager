//! What the keyboard can do everywhere in the window.

use std::{cell::Cell, rc::Rc};

use gtk::{gdk, glib};

use super::{App, page::Page};

impl App {
    pub(super) fn shortcuts(self: &Rc<Self>) -> gtk::EventControllerKey {
        let keys = gtk::EventControllerKey::new();
        // Esc that is held down only takes back one thing, and does not close the window right after it.
        let is_held = Rc::new(Cell::new(false));
        let released = Rc::clone(&is_held);
        keys.connect_key_released(move |_, _, _, _| released.set(false));
        let app = Rc::clone(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
            let number = key.to_unicode().and_then(|key| key.to_digit(10)).map(|number| number as usize);
            match key {
                gdk::Key::Escape if is_held.get() => {}
                gdk::Key::Escape => {
                    if app.close_sheet() || app.step_back() || app.stop_seeking() {
                        is_held.set(true);
                    } else {
                        app.close();
                    }
                }
                gdk::Key::q if control => app.quit(),
                // The page behind a question stays as it is.
                _ if app.has_sheet() => return glib::Propagation::Proceed,
                gdk::Key::comma if control => app.go(Page::Settings),
                gdk::Key::r if control => app.check(),
                gdk::Key::f if control => {
                    if !app.seek() {
                        app.search_programs();
                    }
                }
                // A field with the focus has already taken it.
                gdk::Key::slash if app.seek() => {}
                gdk::Key::b if control => app.build_again(),
                gdk::Key::o if control => app.open_configuration(),
                _ if control => {
                    let page =
                        number.and_then(|number| app.pages_here().get(number.checked_sub(1)?).copied());
                    match page {
                        Some(page) => app.go(page),
                        None => return glib::Propagation::Proceed,
                    }
                }
                _ if !modifiers.contains(gdk::ModifierType::ALT_MASK) && app.press(key) => {}
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        keys
    }
}
