//! What to do before something of the configuration can be changed here: one new file, and one line in a file that belongs
//! to somebody else.

use std::rc::Rc;

use gtk::prelude::*;

use super::{
    App,
    widgets::{Slot, background, button, column, copy_text, icon, icon_button, label, line, paragraph, px},
};
use crate::{
    engine::{explain::Problem, marked::Proposal},
    paths,
};

/// What a page says about its file.
#[derive(Clone, Copy, Debug)]
pub struct Words {
    pub title: &'static str,
    pub text: &'static str,
    /// What the file is, such as "An empty list".
    pub file: &'static str,
    pub make: &'static str,
    pub end: &'static str,
    /// Whether somebody has to see what is in it.
    pub shows_text: bool,
}

pub struct Start {
    pub widget: gtk::Box,
    app: Rc<App>,
    words: Words,
    content: Slot<(Proposal, bool)>,
}

impl Start {
    pub fn new(app: &Rc<App>, words: Words) -> Self {
        let (widget, content) = (column(0.0), Slot::new());
        widget.add_css_class("selected");
        widget.append(&content.place);
        Self { widget, app: Rc::clone(app), words, content }
    }

    pub fn show(&self, proposal: &Proposal) {
        self.content.show((proposal.clone(), self.app.is_working()), |place, (proposal, _)| {
            self.write(place, proposal);
        });
    }

    fn write(&self, place: &gtk::Box, proposal: &Proposal) {
        let (app, words) = (&self.app, self.words);
        place.append(&paragraph(words.title, &["heading"]));
        place.append(&paragraph(words.text, &["dim"]));
        let file = paths::display(&proposal.file);
        if proposal.is_made {
            place.append(&step(1, true, &format!("{file} is there"), &[]));
        } else {
            let (own, wanted) = (Rc::clone(app), proposal.clone());
            let make = button("plus", words.make, &[], move || make(&own, &wanted));
            make.set_halign(gtk::Align::Start);
            let text = words.shows_text.then(|| to_copy(app, proposal.text.trim_end()).upcast());
            let parts: Vec<gtk::Widget> = text.into_iter().chain([make.upcast()]).collect();
            place.append(&step(1, false, &format!("{}, {file}", words.file), &parts));
        }
        let text = "This line in a .nix file next to it, such as configuration.nix or default.nix";
        place.append(&step(2, false, text, &[to_copy(app, &proposal.line).upcast()]));
        let own = Rc::clone(app);
        let look = button("refresh", "Look again", &[], move || own.load(false));
        look.set_halign(gtk::Align::Start);
        place.append(&step(3, false, words.end, &[look.upcast()]));
    }
}

fn step(number: usize, is_done: bool, text: &str, parts: &[gtk::Widget]) -> gtk::Box {
    let row = line(12.0);
    row.add_css_class("step");
    let sign: gtk::Widget =
        if is_done { icon("check").upcast() } else { label(&number.to_string(), &["dim"]).upcast() };
    sign.set_valign(gtk::Align::Start);
    sign.set_width_request(px(16.0));
    let words = column(6.0);
    words.set_hexpand(true);
    words.append(&paragraph(text, if is_done { &["dim"] } else { &[] }));
    for part in parts {
        words.append(part);
    }
    row.append(&sign);
    row.append(&words);
    row
}

fn make(app: &Rc<App>, proposal: &Proposal) {
    let Some(place) = app.data.borrow().place.clone() else { return };
    let (app, proposal) = (Rc::clone(app), proposal.clone());
    background(
        move || proposal.make(&place),
        move |result| {
            if let Err(error) = result {
                let problem = Problem::of(&error);
                app.tell(format!("{problem}. {}", problem.text()), true);
            }
            app.load(false);
        },
    );
}

/// One or more lines for a file of the configuration, with a button that copies them.
pub fn to_copy(app: &Rc<App>, text: &str) -> gtk::Box {
    let row = line(8.0);
    let words = paragraph(text, &["mono"]);
    words.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    words.set_selectable(true);
    row.append(&words);
    let (app, copied) = (Rc::clone(app), text.to_string());
    let copy = icon_button("copy", "Copy", move || {
        copy_text(&copied);
        app.tell("Copied", false);
    });
    copy.add_css_class("small");
    if text.contains('\n') {
        copy.set_valign(gtk::Align::Start);
    }
    row.append(&copy);
    row
}
