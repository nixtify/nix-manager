//! The switches of the configuration: what is in the system, the desktop, the kernel and the boot splash.

use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use gtk::{Align, prelude::*};

use super::{
    App,
    bar::{Action, Bar},
    page::What,
    widgets::{
        Section, badge, chips, choice, clear, column, columns, empty, insert, label, line, paragraph, px,
        setting, toggle,
    },
    words,
};
use crate::engine::switches::{
    self, COMPOSITORS, Catalog, Effect, Feature, KERNEL, SESSION, SHELL, SPLASH, Value,
};

/// "gnome-tools" → "Gnome tools"
pub fn title(key: &str) -> String {
    match key {
        KERNEL => return "Kernel".into(),
        COMPOSITORS => return "Compositors".into(),
        SESSION => return "Starts with".into(),
        SHELL => return "Shell".into(),
        SPLASH => return "Boot splash".into(),
        _ => {}
    }
    let words = key.replace('.', ": ").replace('-', " ");
    let words: Vec<&str> = words.split(' ').map(|word| if word == "ai" { "AI" } else { word }).collect();
    words::sentence(&words.join(" "))
}

pub fn fill(app: &Rc<App>, content: &gtk::Box) {
    clear(content);
    content.append(&label("System", &["title"]));
    let data = app.data.borrow();
    if !data.is_loaded {
        return;
    }
    let Some(catalog) = data.catalog.as_ref().filter(|_| !data.switches.is_empty()) else {
        content.append(&empty(
            "switches",
            "This configuration has no switches",
            "They come from features.nix, in configurations that use nxctl.",
        ));
        return;
    };
    draft(app, catalog);
    let mut parts: Vec<(usize, gtk::Widget)> = Vec::new();
    for fill in [desktop, basics] {
        let part = column(18.0);
        fill(app, &part, catalog);
        if part.first_child().is_some() {
            parts.push((4, part.upcast()));
        }
    }
    for category in categories(catalog) {
        let features: Vec<&Feature> = catalog
            .features
            .iter()
            .filter(|one| one.category == category && data.switches.contains_key(&one.name))
            .collect();
        if !features.is_empty() {
            let part = column(18.0);
            let section = Section::new(&part, &category);
            let mut size = 1;
            for feature in features {
                section.add(&feature_row(app, catalog, feature));
                size += 1 + feature.parts.len();
            }
            parts.push((size, part.upcast()));
        }
    }
    content.append(&columns(parts));
}

fn categories(catalog: &Catalog) -> Vec<String> {
    let mut list = catalog.categories.clone();
    let others: BTreeSet<&String> = catalog.features.iter().map(|one| &one.category).collect();
    for other in others {
        if !list.contains(other) {
            list.push(other.clone());
        }
    }
    list
}

/// The value as it would be after the next build.
fn value(app: &App, key: &str) -> Option<Value> {
    let choices = app.choices.borrow();
    choices.draft.get(key).cloned().or_else(|| app.data.borrow().switches.get(key).cloned())
}

fn set(app: &Rc<App>, key: &str, value: Value) {
    let mut values = app.data.borrow().switches.clone();
    values.extend(app.choices.borrow().draft.clone());
    values.insert(key.into(), value);
    let notes = switches::settle(&mut values);
    {
        let saved = &app.data.borrow().switches;
        values.retain(|key, value| saved.get(key) != Some(value));
    }
    app.choices.borrow_mut().draft = values;
    if notes.is_empty() {
        app.hush()
    } else {
        app.tell(notes.join(". "), false)
    }
    let app = Rc::clone(app);
    gtk::glib::idle_add_local_once(move || app.refresh());
}

/// What was changed here and is not built yet, or waits in the file. A build brings both.
fn draft(app: &Rc<App>, catalog: &Catalog) {
    let draft = app.choices.borrow().draft.clone();
    let pending = app.data.borrow().pending();
    if draft.is_empty() && pending == 0 {
        return;
    }
    let count = |number: usize| words::count(number, "change");
    let effect = draft.keys().map(|key| catalog.effect(key)).max().unwrap_or_default();
    let (title, text) = if draft.is_empty() {
        (format!("{} not built yet", count(pending)), "Already saved in features.nix".to_string())
    } else {
        let names: Vec<String> =
            draft.iter().map(|(key, value)| format!("{}: {}", self::title(key), value.text())).collect();
        let when = match effect {
            Effect::Now => "",
            Effect::Relogin => ". Needs a new login",
            Effect::Reboot => ". Needs a restart",
        };
        (count(draft.len()), format!("{}{when}", names.join(", ")))
    };
    let mut bar = Bar::new(title, text);
    if !draft.is_empty() {
        let undoing = Rc::clone(app);
        let undo = Action::new("", "Undo", move || {
            undoing.choices.borrow_mut().draft.clear();
            undoing.hush();
            undoing.changed(What::CHOICE);
        });
        bar = bar.action(undo.quiet());
    }
    let building = Rc::clone(app);
    let build = Action::new("box", "Build", move || {
        let switches = building.choices.borrow().draft.clone();
        building.prepare(BTreeMap::new(), switches, Vec::new());
    });
    app.dock(bar.action(build.best().ready(!app.is_working())));
}

/// Says that the running system does not have this value yet.
fn mark(app: &App, catalog: &Catalog, key: &str, row: &gtk::Box) {
    let is_waiting = catalog.current.get(key).zip(value(app, key)).is_some_and(|(now, then)| *now != then);
    if is_waiting && let Some(control) = row.last_child() {
        let sign = badge("Not built yet", "mild");
        row.insert_child_after(&sign, control.prev_sibling().as_ref());
    }
}

fn selection(
    app: &Rc<App>,
    catalog: &Catalog,
    section: &Section,
    key: &'static str,
    options: &[String],
    text: &str,
) {
    let Some(Value::Text(current)) = value(app, key) else { return };
    let mut options = options.to_vec();
    if !options.contains(&current) {
        options.push(current.clone());
    }
    let chosen = options.iter().position(|one| *one == current).unwrap_or(0);
    let names: Vec<&str> = options.iter().map(String::as_str).collect();
    let choosing = Rc::clone(app);
    let known = options.clone();
    let list = choice(&names, chosen, move |index| {
        if let Some(name) = known.get(index) {
            set(&choosing, key, Value::Text(name.clone()));
        }
    });
    let row = setting(&title(key), text, &list);
    mark(app, catalog, key, &row);
    section.add(&row);
}

fn desktop(app: &Rc<App>, content: &gtk::Box, catalog: &Catalog) {
    let Some(Value::List(chosen)) = value(app, COMPOSITORS) else { return };
    let section = Section::new(content, "Desktop");
    let mut options = catalog.choices.compositors.clone();
    options.extend(chosen.iter().filter(|name| !catalog.choices.compositors.contains(name)).cloned());
    let row = chips(options.len());
    row.set_halign(Align::End);
    for name in options {
        let is_on = chosen.contains(&name);
        let chip = gtk::ToggleButton::builder().label(&name).active(is_on).build();
        let (choosing, chosen) = (Rc::clone(app), chosen.clone());
        chip.connect_clicked(move |chip| {
            if is_on && chosen.len() == 1 {
                chip.set_active(true);
                choosing.tell("At least one compositor has to stay", false);
                return;
            }
            let mut list = chosen.clone();
            if is_on {
                list.retain(|other| *other != name)
            } else {
                list.push(name.clone())
            }
            set(&choosing, COMPOSITORS, Value::List(list));
        });
        insert(&row, &chip);
    }
    let line = setting("Compositors", "What the login screen offers", &row);
    mark(app, catalog, COMPOSITORS, &line);
    section.add(&line);
    selection(app, catalog, &section, SESSION, &chosen, "The first choice on the login screen");
    selection(app, catalog, &section, SHELL, &catalog.choices.shells, "Draws the bar and the launcher");
}

fn basics(app: &Rc<App>, content: &gtk::Box, catalog: &Catalog) {
    if value(app, KERNEL).is_none() && value(app, SPLASH).is_none() {
        return;
    }
    let section = Section::new(content, "Start");
    selection(app, catalog, &section, KERNEL, &catalog.choices.kernel, "Takes effect after a restart");
    let themes = &catalog.choices.plymouth_themes;
    selection(app, catalog, &section, SPLASH, themes, "The picture while the computer starts");
    let Some(Value::Text(theme)) = value(app, SPLASH) else { return };
    if !crate::engine::splash::is_there() {
        return;
    }
    let preview = super::sheets::splash_button(app, &theme);
    let setting = setting(
        "Preview of the boot splash",
        "It can also be used from the next start on, without a build",
        &preview,
    );
    section.add(&setting);
}

fn feature_row(app: &Rc<App>, catalog: &Catalog, feature: &Feature) -> gtk::Box {
    let whole = column(0.0);
    let is_on = value(app, &feature.name) == Some(Value::Switch(true));
    let when = match feature.effect {
        Effect::Now => "",
        Effect::Relogin => ". Needs a new login",
        Effect::Reboot => ". Needs a restart",
    };
    let row = switch_row(
        app,
        catalog,
        &feature.name,
        &title(&feature.name),
        &format!("{}{when}", feature.description.trim_end_matches('.')),
    );
    whole.append(&row);
    // Parts only matter while the whole is on.
    if is_on && !feature.parts.is_empty() {
        let parts = column(10.0);
        parts.add_css_class("details");
        parts.set_margin_top(px(4.0));
        for part in &feature.parts {
            let key = format!("{}.{}", feature.name, part.name);
            parts.append(&switch_row(app, catalog, &key, &title(&part.name), &part.description));
        }
        whole.append(&parts);
    }
    whole
}

fn switch_row(app: &Rc<App>, catalog: &Catalog, key: &str, name: &str, text: &str) -> gtk::Box {
    // Parts are on unless the file says something else.
    let is_on = value(app, key).is_none_or(|value| value == Value::Switch(true));
    let (switching, wanted) = (Rc::clone(app), key.to_string());
    let switch = toggle(is_on, move |is_on| set(&switching, &wanted, Value::Switch(is_on)));
    switch.update_property(&[gtk::accessible::Property::Label(name)]);
    let row = line(16.0);
    row.add_css_class("setting");
    let words = column(2.0);
    words.set_hexpand(true);
    words.set_valign(Align::Center);
    words.append(&label(name, &[]));
    if !text.is_empty() {
        words.append(&paragraph(&words::sentence(&text.replace('`', "")), &["caption"]));
    }
    row.append(&words);
    row.append(&switch);
    mark(app, catalog, key, &row);
    row
}
