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
    subject::{Standing, Subject, categories},
};
use crate::engine::{
    lists::{Form, Line, List, Release},
    modules,
};

/// Where a program goes if there is no category yet.
const FIRST: &str = "Programs";
/// How the choice of a module is called among the releases.
const MODULE: &str = "module";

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
        let mut names: Vec<String> = categories(&self.app).into_keys().collect();
        if !place.category.is_empty() && !names.contains(&place.category) {
            names.push(place.category.clone());
        }
        names.sort_by_key(|name| name.to_lowercase());
        let mut options: Vec<_> = names.into_iter().map(|name| (name.clone(), name, String::new())).collect();
        options.push((String::new(), "+".into(), "A new category".into()));
        self.categories.show(&options, &place.category);
        let computers = computers(&lists.files);
        self.lists.widget.set_visible(computers.len() > 1);
        self.lists.show(&computers, &place.list);
        let forms = forms(&lists.releases, has_module, &place.form);
        self.forms.widget.set_visible(forms.len() > 1);
        self.forms.show(&forms, form_name(&place.form));
        self.fold.show(&self.app, &short(&place, &computers), false);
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
        let files = data.home.lists().map(|lists| lists.files.as_slice()).unwrap_or_default();
        let is_there = |name: &&String| files.iter().any(|list| list.name == **name);
        let usable = files.iter().rev().find(|list| list.problem.is_none()).or(files.last());
        let list = choices.programs.list.as_ref().filter(is_there).cloned();
        let category = choices.programs.category.clone();
        let form = choices.programs.form.as_ref().filter(|(program, _)| program == name);
        let usual = || if modules::is_needed(name) { Form::Module } else { Form::default() };
        let largest = || categories(&self.app).into_iter().max_by_key(|(_, count)| *count);
        Line {
            list: list.or(usable.map(|list| list.name.clone())).unwrap_or_default(),
            category: category.or(largest().map(|(name, _)| name)).unwrap_or_else(|| FIRST.into()),
            is_on: true,
            form: form.map_or_else(usual, |(_, form)| form.clone()),
        }
    }

    fn take_category(self: &Rc<Self>, name: &str) {
        if name.is_empty() {
            self.ask_category();
        } else {
            let remember = |choice: &mut Choice| choice.category = Some(name.into());
            self.change(|line| line.category = name.into(), remember);
        }
    }

    fn take_list(self: &Rc<Self>, name: &str) {
        self.change(|line| line.list = name.into(), |choice| choice.list = Some(name.into()));
    }

    fn take_form(self: &Rc<Self>, name: &str) {
        let release = Release::ALL.into_iter().find(|release| release.name() == name);
        let form = if name == MODULE { Form::Module } else { Form::Package(release) };
        let Some(program) = self.subject.borrow().as_ref().map(|subject| subject.name.clone()) else {
            return;
        };
        let chosen = form.clone();
        self.change(|line| line.form = form, |choice| choice.form = Some((program, chosen)));
    }

    /// Changes the line of the chosen program. Without one, it is remembered for the next line.
    fn change(&self, change: impl FnOnce(&mut Line), remember: impl FnOnce(&mut Choice)) {
        let subject = self.subject.borrow().clone();
        if !subject.is_some_and(|subject| subject.change(&self.app, change)) {
            choose(&self.app, remember);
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

/// The lists as somebody thinks of them: that of this computer, and those that others read as well.
fn computers(files: &[List]) -> Vec<(String, String, String)> {
    let is_only = |list: &List| files.iter().filter(|other| other.is_own == list.is_own).count() == 1;
    let text = |list: &List| match list.is_own {
        true if is_only(list) => "This one".to_string(),
        false if is_only(list) => "All".into(),
        _ => list.name.clone(),
    };
    files.iter().rev().map(|list| (list.name.clone(), text(list), list.name.clone())).collect()
}

fn form_name(form: &Form) -> &'static str {
    match form {
        Form::Package(release) => release.map(Release::name).unwrap_or_default(),
        Form::Module => MODULE,
    }
}

/// Everything that a program can come from. What is written down already is always one of them.
fn forms(releases: &[Release], has_module: bool, now: &Form) -> Vec<(String, String, String)> {
    let option = |name: &str, text: &str, hint: &str| (name.to_string(), text.to_string(), hint.to_string());
    let mut forms = vec![option("", "Your release", "The same version of Nixpkgs as your system")];
    let is_known = |release: &Release| releases.contains(release) || *now == Form::Package(Some(*release));
    forms.extend(Release::ALL.into_iter().filter(is_known).map(|release| match release {
        Release::Stable => option(release.name(), "Stable", "Older, and it changes only for corrections"),
        Release::Unstable => option(release.name(), "Unstable", "The newest version that there is"),
    }));
    if has_module || *now == Form::Module {
        let hint = "NixOS sets it up as well, which does more than the package alone";
        forms.push(option(MODULE, "NixOS module", hint));
    }
    forms
}

/// A place in a few words.
fn short(place: &Line, computers: &[(String, String, String)]) -> String {
    let category = if place.category.is_empty() { "none" } else { &place.category };
    let computer = computers.iter().find(|(name, ..)| computers.len() > 1 && *name == place.list);
    let computer = match computer.map(|(_, text, _)| text.as_str()) {
        Some("This one") => ", only on this computer".into(),
        Some("All") => ", on all computers".into(),
        Some(list) => format!(", in {list}"),
        None => String::new(),
    };
    let form = match &place.form {
        Form::Package(None) => String::new(),
        Form::Package(Some(release)) => format!(", {}", release.name()),
        Form::Module => ", set up by NixOS".into(),
    };
    format!("{category}{computer}{form}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_in_words() {
        let words = |files: &[&str], list: &str, form: Form| {
            let list_of =
                |name: &&str| List { name: name.to_string(), is_own: *name == "own", ..List::default() };
            let place = Line { list: list.into(), category: "Media".into(), is_on: true, form };
            short(&place, &computers(&files.iter().map(list_of).collect::<Vec<_>>()))
        };
        let usual = Form::default;
        assert_eq!(words(&["a"], "a", usual()), "Media");
        assert_eq!(words(&["a", "own"], "own", usual()), "Media, only on this computer");
        assert_eq!(words(&["a", "own"], "a", Form::Module), "Media, on all computers, set up by NixOS");
        assert_eq!(words(&["a", "b", "own"], "b", usual()), "Media, in b");
        assert_eq!(words(&["a"], "a", Form::Package(Some(Release::Stable))), "Media, stable");
    }

    #[test]
    fn where_it_can_come_from() {
        let names = |releases: &[Release], has_module, now: Form| {
            let forms = forms(releases, has_module, &now);
            forms.into_iter().map(|(_, text, _)| text).collect::<Vec<_>>().join(", ")
        };
        assert_eq!(names(&[], false, Form::default()), "Your release");
        assert_eq!(names(&[Release::Stable], true, Form::default()), "Your release, Stable, NixOS module");
        assert_eq!(names(&[], false, Form::Package(Some(Release::Unstable))), "Your release, Unstable");
    }
}
