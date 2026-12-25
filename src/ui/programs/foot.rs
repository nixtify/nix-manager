//! What can be done with the chosen program. It stands below the details and stays there, however long they are.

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
        widgets::{Slot, Wrap, clear, column, icon, label, line, px, set_class, set_text, text_button},
    },
    facts::Facts,
    item::Key,
    known::Knowledge,
    selected::to_copy,
    subject::{Standing, Subject, categories},
};
use crate::engine::{
    draft::Wish,
    index::Found,
    listfile::plain_name,
    lists::{Home, Line, line_to_copy},
};

/// Where a program goes if there is no category yet.
const FIRST: &str = "Programs";
const STATES: [(&str, &str); 2] = [("on", "On"), ("off", "Off")];

/// One of several, as a row of small buttons that stay while they are used.
struct Chips {
    widget: gtk::Box,
    wrap: Wrap,
    buttons: RefCell<Vec<(String, gtk::ToggleButton)>>,
    choose: Rc<dyn Fn(&str)>,
}

impl Chips {
    fn new(name: &str, choose: impl Fn(&str) + 'static) -> Self {
        let (widget, wrap) = (line(12.0), Wrap::new(2.0));
        let name = label(name, &["dim", "fact-line"]);
        name.set_width_request(px(84.0));
        name.set_valign(gtk::Align::Start);
        wrap.add_css_class("filters");
        wrap.set_hexpand(true);
        widget.append(&name);
        widget.append(&wrap);
        Self { widget, wrap, buttons: RefCell::default(), choose: Rc::new(choose) }
    }

    /// Each option has a name, a text and perhaps a hint.
    fn show(&self, options: &[(String, String, String)], chosen: &str) {
        let is_same = self.buttons.borrow().iter().map(|(name, _)| name).eq(options.iter().map(|one| &one.0));
        if !is_same {
            for (_, button) in self.buttons.take() {
                button.unparent();
            }
            let buttons = options.iter().map(|(name, text, hint)| {
                let words = label(text, &[]);
                let button = gtk::ToggleButton::builder().child(&words).css_classes(["all"]).build();
                button.set_tooltip_text((!hint.is_empty()).then_some(hint));
                let (choose, own) = (Rc::clone(&self.choose), name.clone());
                button.connect_clicked(move |button| {
                    // A click on the chosen one would switch it off.
                    button.set_active(true);
                    choose(&own);
                });
                self.wrap.append(&button);
                (name.clone(), button)
            });
            self.buttons.replace(buttons.collect());
        }
        for (name, button) in &*self.buttons.borrow() {
            button.set_active(name == chosen);
        }
    }

    fn focus(&self) {
        let button = self.buttons.borrow().iter().find(|(_, button)| button.is_active()).cloned();
        if let Some((_, button)) = button {
            button.grab_focus();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Add,
    AddAnyway,
    /// Into a list, although it is in the profile already.
    AddAsWell,
    Allow,
    Keep,
    Remove,
    Update,
    /// Installs it for this user, at once and without the configuration.
    Alone,
    Uninstall,
    SetUp,
}

impl Act {
    fn look(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Add => ("plus", "Add to your configuration", "It is there after the next rebuild"),
            Self::AddAnyway => ("plus", "Add anyway", "Writes it into your configuration all the same"),
            Self::AddAsWell => {
                ("plus", "Add to your configuration", "For every user, after the next rebuild")
            }
            Self::Allow => ("check", "Allow its licence", "Writes that into the list, for this program only"),
            Self::Keep => ("restore", "Keep it", "It stays as it is in your system"),
            Self::Remove => ("delete", "Remove", "Takes it out of your configuration with the next rebuild"),
            Self::Update => ("download", "Update", "Brings this program to its newest version"),
            Self::Alone => {
                ("", "Only for you", "Installs it at once, for your user and without the configuration")
            }
            Self::Uninstall => ("delete", "Remove", "Removes it at once. Your files and its settings stay"),
            Self::SetUp => ("plus", "Add to your configuration", "Shows what is missing for that"),
        }
    }

    /// These start a job, and there is only one at a time.
    fn is_job(self) -> bool {
        matches!(self, Self::Update | Self::Alone | Self::Uninstall)
    }
}

struct Button {
    widget: gtk::Button,
    symbol: gtk::Box,
    text: gtk::Label,
    act: RefCell<Option<Act>>,
}

impl Button {
    fn new() -> Self {
        let (content, symbol, text) = (line(8.0), line(0.0), label("", &[]));
        content.set_halign(gtk::Align::Center);
        content.append(&symbol);
        content.append(&text);
        let widget = gtk::Button::builder().child(&content).build();
        Self { widget, symbol, text, act: RefCell::default() }
    }

    fn show(&self, act: Option<Act>, is_ready: bool) {
        self.widget.set_visible(act.is_some());
        self.widget.set_sensitive(is_ready);
        let Some(act) = act else { return };
        if self.act.replace(Some(act)) == Some(act) {
            return;
        }
        let (symbol, text, hint) = act.look();
        clear(&self.symbol);
        self.symbol.set_visible(!symbol.is_empty());
        if !symbol.is_empty() {
            self.symbol.append(&icon(symbol));
        }
        set_text(&self.text, text);
        set_class(&self.widget, "ghost", symbol.is_empty());
        self.widget.set_tooltip_text(Some(hint));
    }
}

pub struct Foot {
    pub widget: gtk::Box,
    app: Rc<App>,
    known: Rc<Knowledge>,
    states: Chips,
    categories: Chips,
    lists: Chips,
    /// The line for those without lists.
    copy: Slot<Option<String>>,
    buttons: [Button; 3],
    subject: RefCell<Option<Subject>>,
    /// Somebody came here from the list with the keyboard.
    is_led: Cell<bool>,
}

impl Foot {
    pub fn new(app: &Rc<App>, known: &Rc<Knowledge>) -> Rc<Self> {
        Rc::new_cyclic(|own: &std::rc::Weak<Self>| {
            let then = |run: fn(&Rc<Self>, &str)| {
                let own = own.clone();
                move |name: &str| {
                    if let Some(own) = own.upgrade() {
                        run(&own, name);
                    }
                }
            };
            let widget = column(8.0);
            widget.add_css_class("choices");
            let states = Chips::new("state", then(|own, name| own.switch(name == "on")));
            let categories = Chips::new("category", then(Self::take_category));
            let lists = Chips::new("computer", then(Self::take_list));
            let copy = Slot::new();
            let (row, buttons) = (Wrap::new(8.0), [(); 3].map(|()| Button::new()));
            for (at, button) in buttons.iter().enumerate() {
                let own = own.clone();
                button.widget.connect_clicked(move |_| {
                    let Some(own) = own.upgrade() else { return };
                    let act = *own.buttons[at].act.borrow();
                    if let Some(act) = act {
                        own.run(act);
                    }
                });
                row.append(&button.widget);
            }
            for part in [&states.widget, &categories.widget, &lists.widget, &copy.place] {
                widget.append(part);
            }
            widget.append(&row);
            Self {
                widget,
                app: Rc::clone(app),
                known: Rc::clone(known),
                states,
                categories,
                lists,
                copy,
                buttons,
                subject: RefCell::default(),
                is_led: Cell::default(),
            }
        })
    }

    pub fn show(&self, subject: &Subject, facts: &Facts) {
        self.subject.replace(Some(subject.clone()));
        let data = self.app.data.borrow();
        let line = match &subject.standing {
            Standing::Listed { line, .. } => Some(line.clone()),
            _ => None,
        };
        let is_blocked = subject.found.as_ref().is_none_or(|found| found.entry().is_blocked);
        let goes_in =
            matches!(data.home, Home::Lists(_)) && subject.standing == Standing::Free && !is_blocked;
        self.states.widget.set_visible(line.is_some());
        let states = STATES.map(|(name, text)| (name.to_string(), text.to_string(), String::new()));
        self.states.show(&states, if line.as_ref().is_some_and(|line| line.is_on) { "on" } else { "off" });

        let has_place = line.is_some() || goes_in;
        self.categories.widget.set_visible(has_place);
        self.lists
            .widget
            .set_visible(has_place && data.home.lists().is_some_and(|lists| lists.files.len() > 1));
        if has_place {
            let place = line.unwrap_or_else(|| self.proposal());
            self.show_places(&place);
        }

        let attribute = subject.found.as_ref().map(|found| found.entry().attribute.to_string());
        let is_without = data.home == Home::NoModule && subject.standing == Standing::Free && !is_blocked;
        self.copy.show(attribute.filter(|_| is_without), |place, attribute| {
            if let Some(attribute) = attribute {
                place.append(&to_copy(&self.app, &line_to_copy(attribute)));
            }
        });

        let has_lists = data.home.lists().is_some();
        let acts = match &subject.standing {
            Standing::Listed { .. } => {
                let is_refused = !subject.is_allowed && !is_blocked;
                [is_refused.then_some(Act::Allow), Some(Act::Remove), None]
            }
            Standing::Leaving(_) => [Some(Act::Keep), None, None],
            Standing::Mine { news, .. } => {
                let can_add = has_lists && !subject.is_twice && !is_blocked;
                [
                    news.is_some().then_some(Act::Update),
                    can_add.then_some(Act::AddAsWell),
                    Some(Act::Uninstall),
                ]
            }
            Standing::Free => {
                let add = if subject.is_sensible(facts) { Act::Add } else { Act::AddAnyway };
                [Some(if has_lists { add } else { Act::SetUp }), Some(Act::Alone), None]
            }
        };
        for (button, act) in self.buttons.iter().zip(acts) {
            let is_free = act.is_none_or(|act| !act.is_job() || !self.app.is_working());
            let needs_it = matches!(act, Some(Act::Add | Act::AddAnyway | Act::Alone));
            button.show(act, is_free && !(needs_it && is_blocked));
        }
    }

    /// Whether the keyboard has to go back to the list, because it came from there.
    pub fn leave(&self) -> bool {
        self.is_led.take() && self.widget.state_flags().contains(gtk::StateFlags::FOCUS_WITHIN)
    }

    /// Puts the keyboard on what can be done. For something in a list that is its state, and not the button that removes
    /// it.
    pub fn focus(&self) {
        // GTK shows where the keyboard is only after a key that moves it, and Enter is none for it.
        if let Some(window) = self.widget.root().and_downcast::<gtk::Window>() {
            window.set_focus_visible(true);
        }
        self.is_led.set(true);
        if self.states.widget.is_visible() {
            return self.states.focus();
        }
        let button = self.buttons.iter().find(|button| button.widget.is_visible());
        if let Some(button) = button {
            button.widget.grab_focus();
        }
    }

    fn show_places(&self, place: &Line) {
        let mut names: Vec<String> = categories(&self.app).into_keys().collect();
        if !place.category.is_empty() && !names.contains(&place.category) {
            names.push(place.category.clone());
        }
        names.sort_by_key(|name| name.to_lowercase());
        let mut options: Vec<_> = names.into_iter().map(|name| (name.clone(), name, String::new())).collect();
        options.push((String::new(), "+".into(), "A new category".into()));
        self.categories.show(&options, &place.category);
        let data = self.app.data.borrow();
        let Some(lists) = data.home.lists() else { return };
        let count = lists.files.len();
        let lists: Vec<_> = lists
            .files
            .iter()
            .enumerate()
            .rev()
            .map(|(at, list)| {
                let text = match (at + 1 == count, count) {
                    (true, _) => "This one".to_string(),
                    (false, 2) => "All".into(),
                    _ => list.name.clone(),
                };
                (list.name.clone(), text, list.name.clone())
            })
            .collect();
        self.lists.show(&lists, &place.list);
    }

    /// Where something new goes: where the last one went, or where most programs are.
    fn proposal(&self) -> Line {
        let (data, choices) = (self.app.data.borrow(), self.app.choices.borrow());
        let files = data.home.lists().map(|lists| lists.files.as_slice()).unwrap_or_default();
        let is_there = |name: &&String| files.iter().any(|list| list.name == **name);
        let usable = files.iter().rev().find(|list| list.problem.is_none()).or(files.last());
        let list = choices.programs.list.as_ref().filter(is_there).cloned();
        let category = choices.programs.category.clone();
        let largest = || categories(&self.app).into_iter().max_by_key(|(_, count)| *count);
        Line {
            list: list.or(usable.map(|list| list.name.clone())).unwrap_or_default(),
            category: category.or(largest().map(|(name, _)| name)).unwrap_or_else(|| FIRST.into()),
            is_on: true,
        }
    }

    fn switch(&self, is_on: bool) {
        self.change_chosen(|line| line.is_on = is_on);
    }

    fn take_category(self: &Rc<Self>, name: &str) {
        if name.is_empty() {
            self.ask_category();
            return;
        }
        let category = name.to_string();
        if !self.change_chosen(|line| line.category = category.clone()) {
            self.app.choices.borrow_mut().programs.category = Some(category);
            self.app.changed_on(&[Page::Programs], What::CHOICE);
        }
    }

    fn take_list(self: &Rc<Self>, name: &str) {
        let list = name.to_string();
        if !self.change_chosen(|line| line.list = list.clone()) {
            self.app.choices.borrow_mut().programs.list = Some(list);
            self.app.changed_on(&[Page::Programs], What::CHOICE);
        }
    }

    fn ask_category(self: &Rc<Self>) {
        let sheet = sheets::sheet("A new category");
        let entry = gtk::Entry::builder().placeholder_text("Media").max_length(40).build();
        entry.update_property(&[gtk::accessible::Property::Label("Name of the category")]);
        sheet.append(&entry);
        let own = Rc::clone(self);
        let typed = entry.clone();
        let take = move || {
            let name = typed.text().trim().to_string();
            if !name.is_empty() {
                own.app.close_sheet();
                own.take_category(&name);
            }
        };
        let row = line(8.0);
        row.set_halign(gtk::Align::End);
        let closing = Rc::clone(&self.app);
        row.append(&text_button("Cancel", &["ghost"], move || {
            closing.close_sheet();
        }));
        let clicked = take.clone();
        row.append(&text_button("Use it", &["primary"], clicked));
        entry.connect_activate(move |_| take());
        sheet.append(&row);
        self.app.open_sheet(&sheet, 340.0);
        // What was chosen before is shown again if somebody thinks better of it.
        self.app.changed_on(&[Page::Programs], What::CHOICE);
    }

    /// The same for the chosen program. Says whether it is in a list.
    fn change_chosen(&self, change: impl FnOnce(&mut Line)) -> bool {
        let subject = self.subject.borrow().clone();
        subject.is_some_and(|subject| self.change(subject, change))
    }

    fn change(&self, subject: Subject, change: impl FnOnce(&mut Line)) -> bool {
        let Subject { name, standing: Standing::Listed { mut line, .. }, found, is_allowed, .. } = subject
        else {
            return false;
        };
        change(&mut line);
        let allow = found.filter(|_| !is_allowed && line.is_on).map(|found| found.entry().name.to_string());
        self.wish(name, Some(line), allow);
        true
    }

    fn wish(&self, name: String, line: Option<Line>, allow: Option<String>) {
        self.app.want(|wanted| {
            // A licence that was agreed to before stays so.
            let before = wanted.programs.get(&name).and_then(|wish| wish.allow.clone());
            let allow = allow.or(before).filter(|_| line.is_some());
            wanted.programs.insert(name, Wish { line, allow });
        });
    }

    fn run(self: &Rc<Self>, act: Act) {
        let Some(subject) = self.subject.borrow().clone() else { return };
        let app = &self.app;
        let entry = subject.found.as_ref().map(Found::entry);
        match (act, &subject.standing) {
            (Act::Add | Act::AddAnyway | Act::AddAsWell, _) => {
                let Some(entry) = entry else { return };
                let name = plain_name(entry.attribute).unwrap_or_else(|| entry.attribute.into());
                let allow = (!subject.is_allowed).then(|| entry.name.to_string());
                let line = self.proposal();
                app.choices.borrow_mut().programs.chosen = Some(Key::Package(name.clone()));
                self.wish(name, Some(line), allow);
            }
            (Act::Allow, Standing::Listed { line, .. }) => {
                self.wish(subject.name, Some(line.clone()), entry.map(|entry| entry.name.to_string()));
            }
            (Act::Keep, _) => app.want(|wanted| drop(wanted.programs.remove(&subject.name))),
            (Act::Remove, _) => self.wish(subject.name, None, None),
            (Act::Update, _) => app.update_programs(vec![subject.name]),
            (Act::Alone, _) => {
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
            (Act::Allow, _) => {}
        }
        // The same button removes it now, and nobody wants that from one more Enter.
        let is_there = matches!(act, Act::Add | Act::AddAnyway | Act::AddAsWell | Act::Keep);
        if is_there && self.states.widget.is_visible() {
            self.states.focus();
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

    /// Switches a program of the list on or off.
    pub fn turn(&self, key: &Key) {
        let subject = Subject::new(&self.app, key, &self.known);
        self.change(subject, |line| line.is_on = !line.is_on);
    }
}
