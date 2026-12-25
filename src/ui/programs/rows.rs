//! The row of a program: where it is, whether it is on, its name and version, what it is, and what is special about it.

use std::{cell::RefCell, rc::Rc};

use gtk::{Align, prelude::*};

use super::{
    super::{
        columns::{Columns, Width},
        list::Row,
        widgets::{describe, label, set_class, set_text, whole_on_hover},
    },
    item::{Item, Key, Sign, Switch},
};

/// Everything has room for these widths. What is longer loses its end.
const PLACE: f32 = 104.0;
const NAME: f32 = 190.0;
const VERSION: f32 = 104.0;
const SIGN: f32 = 104.0;

/// What a click on the sign of a row does.
pub type Turn = Rc<dyn Fn(&Key)>;

pub struct Line {
    widget: Columns,
    place: gtk::Label,
    cell: gtk::Button,
    name: gtk::Label,
    version: gtk::Label,
    about: gtk::Label,
    sign: gtk::Label,
    key: Rc<RefCell<Option<Key>>>,
}

impl Line {
    pub fn new(turn: &Turn) -> Self {
        let widget = Columns::new(10.0);
        widget.add_css_class("wanted");
        let [place, version, about, sign] = [["dim"]; 4].map(|classes| label("", &classes));
        let name = label("", &[]);
        for label in [&place, &name, &version, &about] {
            whole_on_hover(label);
        }
        let (key, turn): (Rc<RefCell<Option<Key>>>, _) = (Rc::default(), Rc::clone(turn));
        let cell =
            gtk::Button::builder().css_classes(["cell"]).focusable(false).valign(Align::Center).build();
        let own = Rc::clone(&key);
        cell.connect_clicked(move |_| {
            let key = own.borrow().clone();
            if let Some(key) = key {
                turn(&key);
            }
        });
        widget.add(&place, &[(0.0, Width::Fixed(PLACE))]);
        widget.add(&cell, &[(0.0, Width::Own)]);
        widget.add(&name, &[(0.0, Width::UpTo(NAME))]);
        widget.add(&version, &[(500.0, Width::Fixed(VERSION))]);
        widget.add(&about, &[(720.0, Width::UpTo(f32::MAX))]);
        // Beside something that takes all the room there is, it needs no column of its own.
        widget.add(&sign, &[(0.0, Width::Own), (500.0, Width::Fixed(SIGN)), (720.0, Width::Own)]);
        Self { widget, place, cell, name, version, about, sign, key }
    }

    fn show_cell(&self, item: &Item) {
        let is_new = matches!(item.sign, Sign::NotBuilt | Sign::Leaves);
        set_class(&self.cell, "on", item.switch == Switch::On);
        set_class(&self.cell, "new", is_new);
        set_class(&self.cell, "none", item.switch == Switch::None);
        self.cell.set_can_target(item.switch != Switch::None && item.sign != Sign::Leaves);
        match item.switch {
            Switch::On => describe(&self.cell, &format!("Switch {} off", item.name)),
            Switch::Off => describe(&self.cell, &format!("Switch {} on", item.name)),
            Switch::None => self.cell.set_tooltip_text(None),
        }
    }
}

impl Row for Line {
    type Of = Item;

    fn key(item: &Item) -> &str {
        &item.id
    }

    fn widget(&self) -> gtk::Widget {
        self.widget.clone().upcast()
    }

    fn show(&self, item: &Item) {
        self.key.replace(Some(item.key.clone()));
        set_class(&self.widget, "first", item.is_first);
        set_text(&self.place, if item.is_first { &item.place } else { "" });
        self.show_cell(item);
        set_text(&self.name, &item.name);
        set_class(&self.name, "dim", item.switch == Switch::Off);
        set_class(&self.name, "gone", item.sign == Sign::Leaves);
        set_text(&self.version, &item.version);
        set_text(&self.about, &item.about);
        let (text, hint) = words(&item.sign);
        set_text(&self.sign, &text);
        set_class(&self.sign, "bad", matches!(item.sign, Sign::LeftOut(_)));
        self.sign.set_tooltip_text((!hint.is_empty()).then_some(&hint));
    }
}

/// What the row says at its end, and more about that.
fn words(sign: &Sign) -> (String, String) {
    match sign {
        Sign::None => Default::default(),
        Sign::NotBuilt => {
            ("not here yet".into(), "It comes with the next system that you build and switch to".into())
        }
        Sign::Leaves => ("goes away".into(), "The next rebuild takes it out of your system".into()),
        Sign::LeftOut(reason) => ("left out".into(), format!("It {reason}")),
        Sign::News(Some(version)) => (format!("→ {version}"), "There is something newer".into()),
        Sign::News(None) => ("update".into(), "Its source has something newer".into()),
        Sign::Locked => {
            ("locked".into(), "It is installed from one fixed revision, so it never gets an update".into())
        }
    }
}
