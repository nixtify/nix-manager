//! What to do before a program can be added here: two or three lines for files that belong to somebody else.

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

/// Where the module comes from, as the inputs of a flake name it.
const INPUT: &str = "inputs.nix-manager.url = \"github:nixtify/nix-manager\";";
const MODULE: &str = "inputs.nix-manager.nixosModules.default";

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
            Home::NoModule => self.without_module(place),
            Home::Lists(_) => {}
        });
    }

    fn without_list(&self, place: &gtk::Box, proposal: &Proposal) {
        place.append(&paragraph("One file, then you add programs here", &["heading"]));
        let text = "The file lists your programs. You can always change it by hand as well.";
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
        let text = "This line in a .nix file next to it, such as configuration.nix";
        place.append(&step(2, false, text, &[to_copy(&self.app, &proposal.line).upcast()]));
        place.append(&step(3, false, "One rebuild", &[self.rebuild()]));
    }

    fn without_module(&self, place: &gtk::Box) {
        place.append(&paragraph("Programs in your configuration", &["heading"]));
        let text = "With the module of Nix Manager, a program that you add here goes into a list of your \
                    configuration. Without it, you can copy the line for each program.";
        place.append(&paragraph(text, &["dim"]));
        let input = to_copy(&self.app, INPUT).upcast();
        place.append(&step(1, false, "This line in flake.nix, with your other sources", &[input]));
        let module = to_copy(&self.app, MODULE).upcast();
        place.append(&step(2, false, "The module, in the list of modules of your system", &[module]));
        place.append(&step(3, false, "One rebuild. This page then helps with the list", &[self.rebuild()]));
    }

    fn rebuild(&self) -> gtk::Widget {
        let app = Rc::clone(&self.app);
        let rebuild = button("box", "Rebuild", &[], move || app.build_again());
        rebuild.set_sensitive(!self.app.is_working() && self.app.data.borrow().place.is_some());
        rebuild.set_halign(gtk::Align::Start);
        rebuild.upcast()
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
