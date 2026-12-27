//! What can be done with a program, best first. It stands below its name, and the list has the first of it in a row.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk::prelude::*;

use super::{
    super::{
        App,
        page::{Page, What},
        sheets,
        widgets::{Wrap, clear, column, icon, label, line, set_class, set_text},
    },
    choose,
    facts::Facts,
    known::Knowledge,
    places::Places,
};
use crate::{
    engine::{draft::Wish, history::Task, index::Found, listfile::plain_name},
    view::{
        programs::Key,
        subject::{Act, Standing, Subject},
    },
};

fn symbol(act: Act) -> &'static str {
    match act {
        Act::Add | Act::AddAnyway => "plus",
        Act::Allow => "check",
        Act::Keep => "restore",
        Act::Remove | Act::Uninstall => "delete",
        Act::Update | Act::Install => "download",
        Act::AddAsWell | Act::On | Act::Off | Act::Alone | Act::SetUp => "",
    }
}

struct Button {
    widget: gtk::Button,
    symbol: gtk::Box,
    text: gtk::Label,
    act: Cell<Option<Act>>,
}

impl Button {
    fn new() -> Self {
        let (content, symbol, text) = (line(8.0), line(0.0), label("", &[]));
        content.set_halign(gtk::Align::Center);
        content.append(&symbol);
        content.append(&text);
        let widget = gtk::Button::builder().child(&content).build();
        Self { widget, symbol, text, act: Cell::default() }
    }

    fn show(&self, act: Option<Act>, is_ready: bool) {
        self.widget.set_visible(act.is_some());
        self.widget.set_sensitive(is_ready);
        let Some(act) = act.filter(|act| self.act.replace(Some(*act)) != Some(*act)) else { return };
        let (symbol, (text, hint)) = (symbol(act), act.words());
        clear(&self.symbol);
        self.symbol.set_visible(!symbol.is_empty());
        if !symbol.is_empty() {
            self.symbol.append(&icon(symbol));
        }
        set_text(&self.text, text);
        set_class(&self.widget, "primary", act.is_best());
        self.widget.set_tooltip_text(Some(hint));
    }
}

pub struct Acts {
    pub widget: gtk::Box,
    app: Rc<App>,
    known: Rc<Knowledge>,
    places: Rc<Places>,
    buttons: [Button; 3],
    subject: RefCell<Option<Subject>>,
    /// Somebody came here from the list with the keyboard.
    is_led: Cell<bool>,
}

impl Acts {
    pub fn new(app: &Rc<App>, known: &Rc<Knowledge>, places: &Rc<Places>) -> Rc<Self> {
        Rc::new_cyclic(|own: &std::rc::Weak<Self>| {
            let widget = column(8.0);
            widget.add_css_class("acts");
            let (row, buttons) = (Wrap::new(8.0), [(); 3].map(|()| Button::new()));
            for (at, button) in buttons.iter().enumerate() {
                let own = own.clone();
                button.widget.connect_clicked(move |_| {
                    let Some(own) = own.upgrade() else { return };
                    let subject = own.subject.borrow().clone();
                    if let Some((act, subject)) = own.buttons[at].act.get().zip(subject) {
                        own.run(act, &subject);
                    }
                });
                row.append(&button.widget);
            }
            widget.append(&row);
            Self {
                widget,
                app: Rc::clone(app),
                known: Rc::clone(known),
                places: Rc::clone(places),
                buttons,
                subject: RefCell::default(),
                is_led: Cell::default(),
            }
        })
    }

    pub fn show(&self, subject: &Subject, facts: &Facts) {
        self.subject.replace(Some(subject.clone()));
        let is_working = self.app.is_working();
        let acts = subject.acts(facts.details.known(), self.app.data.borrow().home.lists().is_some());
        for (at, button) in self.buttons.iter().enumerate() {
            let act = acts.get(at).copied();
            let is_ready = |act: Act| !(act.is_job() && is_working || act.needs_it() && subject.is_blocked());
            button.show(act, act.is_none_or(is_ready));
        }
    }

    fn has_focus(&self) -> bool {
        let places = &self.places.fold.widget;
        [&self.widget, places].iter().any(|part| part.state_flags().contains(gtk::StateFlags::FOCUS_WITHIN))
    }

    /// Whether the keyboard has to go back to the list, because it came from there.
    pub fn leave(&self) -> bool {
        self.is_led.take() && self.has_focus()
    }

    /// Puts the keyboard on the first button.
    pub fn focus(&self) {
        // GTK shows where the keyboard is only after a key that moves it, and Enter is none for it.
        if let Some(window) = self.widget.root().and_downcast::<gtk::Window>() {
            window.set_focus_visible(true);
        }
        self.is_led.set(true);
        self.buttons[0].widget.grab_focus();
    }

    /// What the button in the row of a program does. A licence is only for somebody who has read about it.
    pub fn start(self: &Rc<Self>, key: &Key) {
        choose(&self.app, |choice| choice.take(key.clone()));
        let subject = super::subject(&self.app, key, &self.known);
        let has_lists = self.app.data.borrow().home.lists().is_some();
        let acts = subject.acts(None, has_lists);
        if let Some(act) = acts.into_iter().find(|act| *act != Act::Allow) {
            self.run(act, &subject);
        }
    }

    fn run(self: &Rc<Self>, act: Act, subject: &Subject) {
        let app = &self.app;
        let entry = subject.found.as_ref().map(Found::entry);
        match (act, &subject.standing) {
            (Act::Add | Act::AddAnyway | Act::AddAsWell, _) => {
                let Some(entry) = entry else { return };
                let name = plain_name(entry.attribute).unwrap_or_else(|| entry.attribute.into());
                let wish = subject.added(self.places.proposal(&name));
                app.choices.borrow_mut().programs.chosen = Some(Key::Package(name.clone()));
                app.wish(&name, wish);
            }
            (Act::Allow, Standing::Listed { line, .. }) => {
                let allow = entry.map(|entry| entry.name.to_string());
                app.wish(&subject.name, Wish { line: Some(line.clone()), allow });
            }
            (Act::Allow, _) => {}
            (Act::Keep, _) => app.want(|wanted| drop(wanted.programs.remove(&subject.name))),
            (Act::On | Act::Off, _) => {
                if let Some(wish) = subject.changed(|line| line.is_on = act == Act::On) {
                    app.wish(&subject.name, wish);
                }
            }
            (Act::Remove, _) => app.wish(&subject.name, Wish { line: None, allow: None }),
            (Act::Update, _) => app.order(Task::UpdatePrograms { names: vec![subject.name.clone()] }),
            (Act::Install | Act::Alone, _) => {
                let Some(entry) = entry else { return };
                self.install(entry.attribute, entry.is_free);
            }
            (Act::Uninstall, _) => {
                let (removing, name) = (Rc::clone(app), subject.name.clone());
                let title = format!("Remove {name}?");
                let text = "It goes at once. Its settings and your files stay.";
                sheets::confirm(app, &title, text, "Remove", move || {
                    removing.order(Task::RemoveProgram { name: name.clone() })
                });
            }
            (Act::SetUp, _) => {
                app.choices.borrow_mut().programs.shows_start = true;
                app.changed_on(&[Page::Programs], What::CHOICE);
            }
        }
        // The same button does something else now, and nobody wants that from one more Enter.
        let is_there = matches!(act, Act::Add | Act::AddAnyway | Act::AddAsWell | Act::Keep);
        if is_there && self.has_focus() {
            self.places.focus();
        }
    }

    fn install(&self, attribute: &str, is_free: bool) {
        if is_free {
            self.app.order(Task::AddProgram { attribute: attribute.into(), allows_unfree: false });
            return;
        }
        let (adding, name) = (Rc::clone(&self.app), attribute.to_string());
        let text = "It is not free software. Nix only installs it if you agree to that.";
        let title = format!("Install {name}?");
        sheets::ask(&self.app, &title, text, "Install", move || {
            adding.order(Task::AddProgram { attribute: name.clone(), allows_unfree: true })
        });
    }
}
