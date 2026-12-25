//! The frame that the modules of the Overview share. A module is made once, and from then on only its words change. What
//! matters stands at the top and the details at the bottom, so that both line up with those of the neighbours.

use gtk::{Align, accessible, pango::EllipsizeMode, prelude::*};

use super::super::{
    look,
    widgets::{card, label, line, px, set_class, set_text, titled},
};
use crate::config::Style;

pub fn is_console() -> bool {
    look().style == Style::Console
}

/// Small words of data, which the console writes in monospace.
pub fn data(text: &str) -> gtk::Label {
    label(text, &["data", if is_console() { "mono" } else { "caption" }])
}

/// Two texts at both ends of a line.
pub fn ends(left: &gtk::Label, right: &gtk::Label) -> gtk::Box {
    let row = line(12.0);
    left.set_hexpand(true);
    row.append(left);
    row.append(right);
    row
}

/// Lets something stand at the bottom of a module, however tall the neighbours are.
pub fn at_bottom(foot: &impl IsA<gtk::Widget>) {
    foot.set_vexpand(true);
    foot.set_valign(Align::End);
    foot.set_margin_top(px(if is_console() { 12.0 } else { 24.0 }));
}

/// Makes one button of all that a module is. It leads to a page.
pub fn way(title: &str, whole: &impl IsA<gtk::Widget>, open: impl Fn() + 'static) -> gtk::Button {
    let widget = gtk::Button::builder().child(whole).css_classes(["way"]).name(title.to_lowercase()).build();
    widget.update_property(&[accessible::Property::Label(title)]);
    widget.connect_clicked(move |_| open());
    widget
}

/// A module that leads to a page. All of it is one button.
pub struct Module {
    pub widget: gtk::Button,
    aside: gtk::Label,
    content: gtk::Box,
}

impl Module {
    pub fn new(title: &str, open: impl Fn() + 'static) -> Self {
        let (aside, content) = (data(""), card(4.0));
        aside.set_ellipsize(EllipsizeMode::None);
        aside.set_visible(false);
        let whole = if is_console() {
            titled(title, Some(aside.upcast_ref()), &content)
        } else {
            // The title is a part of the card here, because all of it is one button.
            content.remove_css_class("card");
            let name = label(title, &["key"]);
            name.set_halign(Align::Start);
            let head = ends(&name, &aside);
            head.set_margin_bottom(px(8.0));
            content.append(&head);
            content.clone().upcast()
        };
        let widget = way(title, &whole, open);
        // What stands at the bottom of a module does not make it taller.
        widget.set_vexpand(false);
        set_class(&widget, "filled", !is_console());
        Self { widget, aside, content }
    }

    pub fn add(&self, part: &impl IsA<gtk::Widget>) {
        self.content.append(part);
    }

    /// The words at the end of the title. `sum` is what somebody hears who cannot see the module.
    pub fn show(&self, aside: &str, sum: &str) {
        if set_text(&self.aside, aside) {
            self.aside.set_visible(!aside.is_empty());
        }
        self.widget.update_property(&[accessible::Property::Description(sum)]);
    }

    /// A small mark beside the title of the one module that waits for somebody.
    pub fn set_marked(&self, is_marked: bool) {
        set_class(&self.widget, "marked", is_marked);
    }
}

/// "7 updates": the number is what somebody sees from far away.
pub struct Headline {
    pub widget: gtk::Box,
    large: gtk::Label,
    rest: gtk::Label,
}

impl Headline {
    pub fn new() -> Self {
        let (widget, large, rest) = (line(8.0), label("", &["title", "version"]), label("", &["dim"]));
        for part in [&large, &rest] {
            part.set_valign(Align::Baseline);
            widget.append(part);
        }
        Self { widget, large, rest }
    }

    pub fn show(&self, large: &str, rest: &str) {
        // The number stays whole, and words give way to it.
        self.large.set_ellipsize(if rest.is_empty() { EllipsizeMode::End } else { EllipsizeMode::None });
        set_text(&self.large, large);
        set_text(&self.rest, rest);
    }
}
