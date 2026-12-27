//! Where the line of a program stands: in which category, and in the list of which computers. And where the program
//! comes from.

use std::{cell::RefCell, rc::Rc};

use gtk::prelude::*;

use super::{
    super::{
        App,
        page::{Page, What},
        sheets,
        widgets::{Wrap, label, line, px, text_button},
    },
    Choice, choose,
    fold::Fold,
};
use crate::{
    engine::lists::Line,
    view::{
        about,
        subject::{self, Standing, Subject, categories},
    },
};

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
        name.set_width_request(px(super::NAMES));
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
}

pub struct Places {
    pub fold: Fold,
    app: Rc<App>,
    categories: Chips,
    lists: Chips,
    forms: Chips,
    subject: RefCell<Option<Subject>>,
}

impl Places {
    pub fn new(app: &Rc<App>) -> Rc<Self> {
        Rc::new_cyclic(|own: &std::rc::Weak<Self>| {
            let then = |run: fn(&Rc<Self>, &str)| {
                let own = own.clone();
                move |name: &str| {
                    if let Some(own) = own.upgrade() {
                        run(&own, name);
                    }
                }
            };
            let fold = Fold::new(app, "category");
            let categories = Chips::new("", then(Self::take_category));
            let lists = Chips::new("computer", then(Self::take_list));
            let forms = Chips::new("from", then(Self::take_form));
            for chips in [&categories, &lists, &forms] {
                fold.inside.append(&chips.widget);
            }
            Self { fold, app: Rc::clone(app), categories, lists, forms, subject: RefCell::default() }
        })
    }

    /// Shows where a program is, or where it would go.
    pub fn show(&self, subject: &Subject, has_module: bool) {
        self.subject.replace(Some(subject.clone()));
        let data = self.app.data.borrow();
        let place = match &subject.standing {
            Standing::Listed { line, .. } => Some(line.clone()),
            Standing::Free if !subject.is_blocked() => Some(self.proposal(&subject.name)),
            _ => None,
        };
        let known = place.zip(data.home.lists());
        self.fold.widget.set_visible(known.is_some());
        let Some((place, lists)) = known else { return };
        let choices = self.app.choices.borrow();
        let mut names: Vec<String> = categories(lists, choices.draft.now()).into_keys().collect();
        drop(choices);
        if !place.category.is_empty() && !names.contains(&place.category) {
            names.push(place.category.clone());
        }
        names.sort_by_key(|name| name.to_lowercase());
        let mut options: Vec<_> = names.into_iter().map(|name| (name.clone(), name, String::new())).collect();
        options.push((String::new(), "+".into(), "A new category".into()));
        self.categories.show(&options, &place.category);
        let computers = about::computers(&lists.files);
        self.lists.widget.set_visible(computers.len() > 1);
        self.lists.show(&computers, &place.list);
        let forms = about::forms(&lists.releases, has_module, &place.form);
        self.forms.widget.set_visible(forms.len() > 1);
        self.forms.show(&forms, about::form_name(&place.form));
        self.fold.show(&self.app, &about::place(&place, &computers), false);
    }

    /// Puts the keyboard here, if there is something to choose.
    pub fn focus(&self) {
        if self.fold.widget.is_visible() {
            self.fold.focus();
        }
    }

    /// Where something new goes: where the last one went, or where most programs are.
    pub fn proposal(&self, name: &str) -> Line {
        let (data, choices) = (self.app.data.borrow(), self.app.choices.borrow());
        subject::proposal(data.home.lists(), choices.draft.now(), &choices.programs.next, name)
    }

    fn take_category(self: &Rc<Self>, name: &str) {
        if name.is_empty() {
            self.ask_category();
        } else {
            let remember = |choice: &mut Choice| choice.next.category = Some(name.into());
            self.change(|line| line.category = name.into(), remember);
        }
    }

    fn take_list(self: &Rc<Self>, name: &str) {
        self.change(|line| line.list = name.into(), |choice| choice.next.list = Some(name.into()));
    }

    fn take_form(self: &Rc<Self>, name: &str) {
        let form = about::form(name);
        let Some(program) = self.subject.borrow().as_ref().map(|subject| subject.name.clone()) else {
            return;
        };
        let chosen = form.clone();
        self.change(|line| line.form = form, |choice| choice.next.form = Some((program, chosen)));
    }

    /// Changes the line of the chosen program. Without one, it is remembered for the next line.
    fn change(&self, change: impl FnOnce(&mut Line), remember: impl FnOnce(&mut Choice)) {
        let subject = self.subject.borrow().clone();
        let wish = subject.as_ref().and_then(|subject| subject.changed(change));
        match (subject, wish) {
            (Some(subject), Some(wish)) => self.app.wish(&subject.name, wish),
            _ => choose(&self.app, remember),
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
}
