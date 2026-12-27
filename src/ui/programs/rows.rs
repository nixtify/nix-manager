//! The rows of the list: the name of a group, or a program with its icon, its version, what it is, and at the right what
//! matters about it.

use std::{cell::RefCell, rc::Rc};

use gtk::{Align, prelude::*};

use super::{
    super::{
        columns::{Columns, Width},
        list,
        widgets::{describe, label, line, set_class, set_text, text_button, whole_on_hover},
    },
    album::Album,
    face::Face,
};
use crate::view::programs::{Item, Key, Offer, Row, Sign, Switch};

/// Everything has room for these widths. What is longer loses its end.
const ICON: f32 = 18.0;
const NAME: f32 = 220.0;
const VERSION: f32 = 104.0;
const SIGN: f32 = 104.0;

/// What the button of a row does.
pub type Start = Rc<dyn Fn(&Key)>;

pub struct Line {
    widget: gtk::Box,
    /// The name of a group, a line from there to its number, and the number.
    title: gtk::Label,
    rule: gtk::Separator,
    count: gtk::Label,
    program: Columns,
    face: Rc<Face>,
    name: gtk::Label,
    version: gtk::Label,
    about: gtk::Label,
    /// The version that an update brings.
    next: gtk::Label,
    sign: gtk::Label,
    update: gtk::Button,
    /// In the place of the sign, as long as the mouse is there.
    offer: gtk::Button,
    key: Rc<RefCell<Option<Key>>>,
    can_start: Rc<dyn Fn() -> bool>,
}

/// Whether this is the row of a program, and not the name of a group.
pub fn is_program(widget: &gtk::Widget) -> bool {
    widget.has_css_class("wanted") && !widget.has_css_class("part")
}

impl Line {
    pub fn new(album: &Rc<Album>, start: &Start, can_start: &Rc<dyn Fn() -> bool>) -> Self {
        let (widget, program) = (line(12.0), Columns::new(10.0));
        widget.add_css_class("wanted");
        let (title, count) = (label("", &[]), label("", &["caption"]));
        let rule = gtk::Separator::new(gtk::Orientation::Horizontal);
        rule.set_hexpand(true);
        for part in [title.upcast_ref::<gtk::Widget>(), rule.upcast_ref(), count.upcast_ref()] {
            // It belongs to what is below it.
            part.set_valign(Align::End);
            widget.append(part);
        }
        program.set_hexpand(true);
        widget.append(&program);

        let [name, version, about, next, sign] =
            [&[][..], &["dim"], &["dim"], &["dim"], &["dim", "sign"]].map(|classes| label("", classes));
        for label in [&name, &version, &about] {
            whole_on_hover(label);
        }
        let key: Rc<RefCell<Option<Key>>> = Rc::default();
        let press = || {
            let (key, start) = (Rc::clone(&key), Rc::clone(start));
            move || {
                let key = key.borrow().clone();
                if let Some(key) = key {
                    start(&key);
                }
            }
        };
        let update = text_button("Update", &["badge", "new"], press());
        let offer = text_button("", &["badge", "act"], press());
        for button in [&update, &offer] {
            button.set_focusable(false);
            button.set_valign(Align::Center);
        }
        offer.set_halign(Align::End);
        let marks = line(0.0);
        marks.set_vexpand(true);
        sign.set_hexpand(true);
        sign.set_xalign(1.0);
        marks.append(&sign);
        marks.append(&update);
        // Both stand in the same place.
        let end = gtk::Grid::new();
        end.attach(&marks, 0, 0, 1, 1);
        end.attach(&offer, 0, 0, 1, 1);

        let face = Face::new(album, ICON);
        program.add(&face.widget, &[(0.0, Width::Own)]);
        program.add(&name, &[(0.0, Width::UpTo(NAME))]);
        program.add(&version, &[(460.0, Width::Fixed(VERSION))]);
        program.add(&about, &[(680.0, Width::UpTo(f32::MAX))]);
        program.add(&next, &[(680.0, Width::Own)]);
        program.add(&end, &[(0.0, Width::Fixed(SIGN)), (680.0, Width::Own)]);
        let can_start = Rc::clone(can_start);
        Self {
            widget,
            title,
            rule,
            count,
            program,
            face,
            name,
            version,
            about,
            next,
            sign,
            update,
            offer,
            key,
            can_start,
        }
    }

    fn show_program(&self, item: &Item) {
        self.key.replace(Some(item.key.clone()));
        self.face.show(item.icon.as_ref());
        self.face.widget.set_color(if item.switch == Switch::Off { 0.0 } else { 1.0 });
        set_text(&self.name, &item.name);
        set_class(&self.widget, "off", item.switch == Switch::Off || item.sign == Sign::Leaves);
        set_class(&self.name, "gone", item.sign == Sign::Leaves);
        set_text(&self.version, &item.version);
        set_text(&self.about, &item.about);
        let (text, hint) = match &item.sign {
            Sign::None if item.switch == Switch::Off => ("off".into(), String::new()),
            Sign::NotBuilt if item.switch == Switch::Off => {
                ("off".into(), "It is not there after the next rebuild".into())
            }
            sign => words(sign),
        };
        set_text(&self.sign, &text);
        set_class(&self.sign, "bad", item.sign == Sign::Broken);
        self.sign.set_tooltip_text((!hint.is_empty()).then_some(&hint));

        let offer = item.offer();
        self.update.set_visible(offer == Some(Offer::Update));
        self.update.set_sensitive((self.can_start)());
        let next = if let Sign::News(Some(version)) = &item.sign { version } else { "" };
        set_text(&self.next, &if next.is_empty() { String::new() } else { format!("→ {next}") });
        let to = if next.is_empty() { String::new() } else { format!(" to {next}") };
        describe(&self.update, &format!("Update {}{to}", item.name));
        let other = offer.filter(|offer| *offer != Offer::Update);
        self.offer.set_visible(other.is_some());
        set_class(&self.widget, "offers", other.is_some());
        set_class(&self.widget, "new", other == Some(Offer::Install));
        if let Some(offer) = other {
            let text = match offer {
                Offer::Install => "Install",
                Offer::Keep => "Keep",
                Offer::On => "Switch on",
                Offer::Off | Offer::Update => "Switch off",
            };
            self.offer.set_label(text);
            let name = format!("{text}: {}", item.name);
            self.offer.update_property(&[gtk::accessible::Property::Label(&name)]);
        }
    }
}

impl list::Row for Line {
    type Of = Row;

    fn key(row: &Row) -> &str {
        match row {
            Row::Title { id, .. } => id,
            Row::Program(item) => &item.id,
        }
    }

    fn is_title(row: &Row) -> bool {
        matches!(row, Row::Title { .. })
    }

    fn widget(&self) -> gtk::Widget {
        self.widget.clone().upcast()
    }

    fn show(&self, row: &Row) {
        let is_title = Self::is_title(row);
        for part in [self.title.upcast_ref::<gtk::Widget>(), self.rule.upcast_ref(), self.count.upcast_ref()]
        {
            part.set_visible(is_title);
        }
        self.program.set_visible(!is_title);
        match row {
            Row::Title { name, count, .. } => {
                set_text(&self.title, name);
                set_text(&self.count, &count.to_string());
            }
            Row::Program(item) => self.show_program(item),
        }
    }
}

/// What the row says at its end, and more about that.
fn words(sign: &Sign) -> (String, String) {
    let (text, hint) = match sign {
        // Its button says enough.
        Sign::None | Sign::News(_) => ("", ""),
        Sign::NotBuilt => ("not here yet", "It comes with the next system that you build and switch to"),
        Sign::Leaves => ("goes away", "The next rebuild takes it out of your system"),
        Sign::Locked => ("locked", "It is installed from one fixed revision, so it never gets an update"),
        Sign::From(release) => (release.name(), "It comes from another release than the rest of your system"),
        Sign::Here(place) => (*place, ""),
        Sign::NotFree => ("not free", "Its licence has to be allowed first"),
        Sign::Broken => ("broken", "Nix does not build it right now"),
    };
    (text.into(), hint.into())
}
