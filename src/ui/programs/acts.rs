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
        widgets::{Slot, Wrap, clear, column, icon, label, line, set_class, set_text},
    },
    choose,
    facts::Facts,
    item::Key,
    known::Knowledge,
    places::Places,
    selected::to_copy,
    subject::{Standing, Subject},
};
use crate::engine::{
    index::Found,
    listfile::plain_name,
    lists::{Home, line_to_copy},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Add,
    AddAnyway,
    /// Into a list, although it is in the profile already.
    AddAsWell,
    Allow,
    Keep,
    On,
    Off,
    Remove,
    Update,
    /// For this user, at once and without the configuration.
    Install,
    /// The same, where the configuration has a list as well.
    Alone,
    Uninstall,
    SetUp,
}

impl Act {
    fn look(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Add => {
                ("plus", "Install", "Writes it into your configuration. It is there after the next rebuild")
            }
            Self::AddAnyway => ("plus", "Install anyway", "Writes it into your configuration all the same"),
            Self::AddAsWell => {
                ("", "Into your configuration", "It is there for every user after the next rebuild")
            }
            Self::Allow => ("check", "Allow its licence", "Writes that into the list, for this program only"),
            Self::Keep => ("restore", "Keep it", "It stays as it is in your system"),
            Self::On => ("", "Switch on", "It is there after the next rebuild"),
            Self::Off => ("", "Switch off", "Its line stays in your configuration, and the program goes"),
            Self::Remove => ("delete", "Remove", "Takes it out of your configuration with the next rebuild"),
            Self::Update => ("download", "Update", "Brings this program to its newest version"),
            Self::Install => {
                ("download", "Install", "Installs it at once, for your user and without the configuration")
            }
            Self::Alone => {
                ("", "Only for you", "Installs it at once, for your user and without the configuration")
            }
            Self::Uninstall => ("delete", "Remove", "Removes it at once. Your files and its settings stay"),
            Self::SetUp => ("", "Into your configuration", "Shows what is missing for that"),
        }
    }

    /// Something that most people come for. Taking away what is there is never that.
    fn is_best(self) -> bool {
        matches!(self, Self::Add | Self::Allow | Self::Keep | Self::Update | Self::Install)
    }

    /// These start a job, and there is only one at a time.
    fn is_job(self) -> bool {
        matches!(self, Self::Update | Self::Install | Self::Alone | Self::Uninstall)
    }

    /// For something that Nix does not build, they would do nothing.
    fn needs_it(self) -> bool {
        matches!(self, Self::Add | Self::AddAnyway | Self::Install | Self::Alone)
    }
}

/// Everything that makes sense for a program, best first.
fn acts(subject: &Subject, facts: &Facts, has_lists: bool) -> Vec<Act> {
    let is_blocked = subject.is_blocked();
    match &subject.standing {
        Standing::Listed { line, .. } => {
            let is_refused = !subject.is_allowed && !is_blocked;
            let turn = if line.is_on { Act::Off } else { Act::On };
            let allow = is_refused.then_some(Act::Allow);
            allow.into_iter().chain([turn, Act::Remove]).collect()
        }
        Standing::Leaving(_) => vec![Act::Keep],
        Standing::Mine { news, .. } => {
            let can_add = has_lists && !subject.is_twice && !is_blocked;
            let update = news.is_some().then_some(Act::Update);
            let add = can_add.then_some(Act::AddAsWell);
            update.into_iter().chain([Act::Uninstall]).chain(add).collect()
        }
        Standing::Free if has_lists => {
            let add = if subject.is_sensible(facts) { Act::Add } else { Act::AddAnyway };
            vec![add, Act::Alone]
        }
        Standing::Free => vec![Act::Install, Act::SetUp],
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
        let (symbol, text, hint) = act.look();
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
    /// The line for those without the module.
    copy: Slot<Option<String>>,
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
            let copy = Slot::new();
            widget.append(&row);
            widget.append(&copy.place);
            Self {
                widget,
                app: Rc::clone(app),
                known: Rc::clone(known),
                places: Rc::clone(places),
                buttons,
                copy,
                subject: RefCell::default(),
                is_led: Cell::default(),
            }
        })
    }

    pub fn show(&self, subject: &Subject, facts: &Facts) {
        self.subject.replace(Some(subject.clone()));
        let data = self.app.data.borrow();
        let is_working = self.app.is_working();
        let acts = acts(subject, facts, data.home.lists().is_some());
        for (at, button) in self.buttons.iter().enumerate() {
            let act = acts.get(at).copied();
            let is_ready = |act: Act| !(act.is_job() && is_working || act.needs_it() && subject.is_blocked());
            button.show(act, act.is_none_or(is_ready));
        }
        let is_without =
            data.home == Home::NoModule && subject.standing == Standing::Free && !subject.is_blocked();
        let attribute = subject.found.as_ref().map(|found| found.entry().attribute.to_string());
        self.copy.show(attribute.filter(|_| is_without), |place, attribute| {
            if let Some(attribute) = attribute {
                place.append(&to_copy(&self.app, &line_to_copy(attribute)));
            }
        });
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
        let subject = Subject::new(&self.app, key, &self.known);
        let has_lists = self.app.data.borrow().home.lists().is_some();
        let acts = acts(&subject, &Facts::default(), has_lists);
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
                let allow = (!subject.is_allowed).then(|| entry.name.to_string());
                let line = self.places.proposal();
                app.choices.borrow_mut().programs.chosen = Some(Key::Package(name.clone()));
                app.wish(&name, Some(line), allow);
            }
            (Act::Allow, Standing::Listed { line, .. }) => {
                let allow = entry.map(|entry| entry.name.to_string());
                app.wish(&subject.name, Some(line.clone()), allow);
            }
            (Act::Allow, _) => {}
            (Act::Keep, _) => app.want(|wanted| drop(wanted.programs.remove(&subject.name))),
            (Act::On | Act::Off, _) => _ = subject.change(app, |line| line.is_on = act == Act::On),
            (Act::Remove, _) => app.wish(&subject.name, None, None),
            (Act::Update, _) => app.update_programs(vec![subject.name.clone()]),
            (Act::Install | Act::Alone, _) => {
                let Some(entry) = entry else { return };
                self.install(entry.attribute, entry.is_free);
            }
            (Act::Uninstall, _) => {
                let (removing, name) = (Rc::clone(app), subject.name.clone());
                let title = format!("Remove {name}?");
                let text = "It goes at once. Its settings and your files stay.";
                sheets::confirm(app, &title, text, "Remove", move || removing.remove_program(&name));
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
            self.app.add_program(attribute, false);
            return;
        }
        let (adding, name) = (Rc::clone(&self.app), attribute.to_string());
        let text = "It is not free software. Nix only installs it if you agree to that.";
        let title = format!("Install {name}?");
        sheets::ask(&self.app, &title, text, "Install", move || adding.add_program(&name, true));
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::subject::tests::{listed, mine, subject},
        *,
    };
    use crate::engine::lists::State;

    #[test]
    fn what_can_be_done() {
        let acts = |mark, standing, has_lists| acts(&subject(mark, standing), &Facts::default(), has_lists);
        let left_out = || State::LeftOut("is not free".into());
        assert_eq!(acts("", listed(true, State::Built), true), [Act::Off, Act::Remove]);
        assert_eq!(acts("", listed(false, State::Built), true), [Act::On, Act::Remove]);
        assert_eq!(acts("u", listed(true, left_out()), true), [Act::Allow, Act::Off, Act::Remove]);
        assert_eq!(acts("b", listed(true, left_out()), true), [Act::Off, Act::Remove]);
        assert_eq!(acts("", mine(Some(None)), true), [Act::Update, Act::Uninstall, Act::AddAsWell]);
        assert_eq!(acts("", mine(None), false), [Act::Uninstall]);
        assert_eq!(acts("", Standing::Free, true), [Act::Add, Act::Alone]);
        assert_eq!(acts("", Standing::Free, false), [Act::Install, Act::SetUp]);
    }
}
