//! A line that says something in short, and has the rest below it for those who want to know.

use std::rc::Rc;

use gtk::{Align, prelude::*};

use super::{
    super::{
        App,
        widgets::{column, icon, label, line, px, set_class, set_text},
    },
    choose,
};

pub struct Fold {
    pub widget: gtk::Box,
    head: gtk::Button,
    sign: gtk::DrawingArea,
    short: gtk::Label,
    pub inside: gtk::Box,
    name: &'static str,
}

impl Fold {
    pub fn new(app: &Rc<App>, name: &'static str) -> Self {
        let (widget, row, inside) = (column(0.0), line(12.0), column(0.0));
        let (sign, title, short) = (icon("next"), label(name, &["dim"]), label("", &[]));
        sign.add_css_class("chevron");
        let front = line(4.0);
        front.set_width_request(px(super::NAMES));
        front.set_hexpand(false);
        front.append(&title);
        title.set_hexpand(true);
        front.append(&sign);
        short.set_hexpand(true);
        row.append(&front);
        row.append(&short);
        let head = gtk::Button::builder().child(&row).css_classes(["open", "fold"]).build();
        head.set_halign(Align::Fill);
        let app = Rc::clone(app);
        head.connect_clicked(move |_| {
            choose(&app, |choice| {
                if !choice.opened.remove(name) {
                    choice.opened.insert(name);
                }
            });
        });
        inside.add_css_class("folded");
        widget.append(&head);
        widget.append(&inside);
        Self { widget, head, sign, short, inside, name }
    }

    /// Shows it with a few words about what is in it. If they are only its beginning, they go when it is open.
    pub fn show(&self, app: &App, short: &str, is_beginning: bool) {
        let is_open = app.choices.borrow().programs.opened.contains(self.name);
        set_text(&self.short, if is_open && is_beginning { "" } else { short });
        self.inside.set_visible(is_open);
        set_class(&self.sign, "down", is_open);
        self.head.update_state(&[gtk::accessible::State::Expanded(Some(is_open))]);
    }

    pub fn focus(&self) {
        self.head.grab_focus();
    }
}
