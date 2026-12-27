//! What to do before a program can be added here: one new file, and one line in a file that belongs to somebody else.

use std::rc::Rc;

use gtk::prelude::*;

use super::{
    super::{
        App,
        widgets::{Slot, background, button, column, icon, label, line, paragraph, px},
    },
    selected::to_copy,
};
use crate::{
    engine::{
        explain::Problem,
        lists::{Home, Proposal},
    },
    paths,
};

pub struct Start {
    pub widget: gtk::Box,
    app: Rc<App>,
    content: Slot<(Home, bool)>,
}

impl Start {
    pub fn new(app: &Rc<App>) -> Self {
        let (widget, content) = (column(0.0), Slot::new());
        widget.add_css_class("selected");
        widget.append(&content.place);
        Self { widget, app: Rc::clone(app), content }
    }

    pub fn show(&self, home: &Home) {
        self.content.show((home.clone(), self.app.is_working()), |place, (home, _)| match home {
            Home::NoList(proposal) => self.without_list(place, proposal),
            Home::Lists(_) => {}
        });
    }

    fn without_list(&self, place: &gtk::Box, proposal: &Proposal) {
        place.append(&paragraph("One file, then you add programs here", &["heading"]));
        let text = "The file lists your programs, and only those are shown here. Whatever else your configuration \
                    installs stays where it is. You can always change the file by hand as well.";
        place.append(&paragraph(text, &["dim"]));
        let file = paths::display(&proposal.file);
        if proposal.is_made {
            place.append(&step(1, true, &format!("{file} is there"), &[]));
        } else {
            let (app, wanted) = (Rc::clone(&self.app), proposal.clone());
            let make = button("plus", "Make the list", &[], move || make(&app, &wanted));
            make.set_halign(gtk::Align::Start);
            place.append(&step(1, false, &format!("An empty list, {file}"), &[make.upcast()]));
        }
        let text = "This line in a .nix file next to it, such as configuration.nix or default.nix";
        place.append(&step(2, false, text, &[to_copy(&self.app, &proposal.line).upcast()]));
        let app = Rc::clone(&self.app);
        let look = button("refresh", "Look again", &[], move || app.load(false));
        look.set_halign(gtk::Align::Start);
        place.append(&step(3, false, "The list is here as soon as both are there", &[look.upcast()]));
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
