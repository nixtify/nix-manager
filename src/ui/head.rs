//! The top of a page: what it says in one line, quiet words below that, and at the right edge the one thing that can
//! always be done with the page as a whole. All of it stays where it is, whatever it says.

use gtk::{Align, prelude::*};

use super::widgets::{button, column, label, line, set_class, set_text, whole_on_hover};

pub struct Head {
    pub widget: gtk::Box,
    title: gtk::Label,
    note: gtk::Label,
    action: Option<gtk::Button>,
}

impl Head {
    pub fn new() -> Self {
        let widget = line(16.0);
        let words = column(4.0);
        words.set_hexpand(true);
        let (title, note) = (label("", &["title"]), label("", &["dim"]));
        title.set_widget_name("title");
        whole_on_hover(&note);
        words.append(&title);
        words.append(&note);
        widget.append(&words);
        Self { widget, title, note, action: None }
    }

    /// What stands at the right edge, like "Check". `hint` says more, and names the key.
    pub fn action(mut self, symbol: &str, text: &str, hint: &str, run: impl Fn() + 'static) -> Self {
        let button = button(symbol, text, &[], run);
        button.set_widget_name("action");
        button.set_valign(Align::Center);
        button.set_tooltip_text(Some(hint));
        self.widget.append(&button);
        self.action = Some(button);
        self
    }

    /// Something else that stands there, like a switch.
    pub fn with(self, aside: &impl IsA<gtk::Widget>) -> Self {
        aside.set_valign(Align::Center);
        self.widget.append(aside);
        self
    }

    pub fn show(&self, title: &str, note: &str) {
        set_text(&self.title, title);
        set_text(&self.note, note);
    }

    /// Turns the symbol of the action while it works.
    pub fn set_busy(&self, is_busy: bool) {
        if let Some(action) = &self.action {
            set_class(action, "turning", is_busy);
        }
    }
}
