//! The rows of the page. They stay the same widgets, and show what the system would have after the next build.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk::{Align, prelude::*};

use super::{
    super::{
        App, look,
        pane::Pane,
        sheets,
        widgets::{
            Slot, Wrap, badge, button, column, label, line, paragraph, px, separator, set_text,
            whole_on_hover,
        },
    },
    choose, chosen,
};
use crate::{
    engine::switches::Value,
    view::system::{Group, Item, Kind, Known, turned},
};

/// How long the parts of a feature take to come, in milliseconds.
const OPENING: u32 = 160;

/// A pane with rows in groups. It is written anew only when there are other things to choose from.
pub struct Rows {
    pub pane: Pane,
    app: Rc<App>,
    groups: Slot<Vec<Group>>,
    rows: RefCell<Vec<Row>>,
}

struct Row {
    whole: gtk::Box,
    key: String,
    sign: gtk::Label,
    control: Control,
    /// Set while the program itself changes the control.
    is_written: Rc<Cell<bool>>,
    parts: Vec<Row>,
    below: gtk::Revealer,
}

enum Control {
    Switch(gtk::Switch),
    One(gtk::DropDown, Rc<RefCell<Vec<String>>>),
    Several(Wrap, RefCell<Vec<(String, gtk::ToggleButton)>>),
    Preview,
}

impl Rows {
    pub fn new(app: &Rc<App>, title: &str) -> Self {
        let (pane, groups) = (Pane::new(title), Slot::new());
        groups.place.add_css_class("switches");
        pane.set_content(&groups.place);
        Self { pane, app: Rc::clone(app), groups, rows: RefCell::default() }
    }

    pub fn update(&self, groups: Vec<Group>, known: &Known) {
        self.pane.set_visible(!groups.is_empty());
        self.groups.show(groups, |place, groups| {
            let mut rows = Vec::new();
            for group in groups {
                if let Some(name) = &group.name {
                    place.append(&label(name, &["caption", "group"]));
                }
                for (at, item) in group.items.iter().enumerate() {
                    if at > 0 {
                        place.append(&separator());
                    }
                    let row = Row::new(&self.app, item);
                    place.append(&row.whole);
                    rows.push(row);
                }
            }
            self.rows.replace(rows);
        });
        self.rows.borrow().iter().for_each(|row| row.update(&self.app, known));
    }
}

impl Row {
    fn new(app: &Rc<App>, item: &Item) -> Self {
        let (whole, first, words, title) = (column(0.0), line(16.0), column(2.0), line(8.0));
        whole.add_css_class("choice");
        words.set_hexpand(true);
        words.set_valign(Align::Center);
        let (name, sign) = (label(&item.name, &[]), badge("", "mild"));
        whole_on_hover(&name);
        title.append(&name);
        title.append(&sign);
        words.append(&title);
        words.append(&paragraph(&item.text, &["caption"]));
        first.append(&words);
        whole.append(&first);

        let is_written = Rc::<Cell<bool>>::default();
        let control = Control::new(app, item, &is_written);
        match &control {
            Control::Switch(switch) => first.append(switch),
            Control::One(list, _) => first.append(list),
            // They need more room than there is beside the words.
            Control::Several(place, _) => {
                place.set_margin_top(px(8.0));
                whole.append(place);
            }
            Control::Preview => first.append(&preview(app, &item.key)),
        }

        let inside = column(0.0);
        inside.add_css_class("details");
        let parts: Vec<Self> = item.parts.iter().map(|part| Self::new(app, part)).collect();
        parts.iter().for_each(|part| inside.append(&part.whole));
        let below = gtk::Revealer::builder()
            .child(&inside)
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .transition_duration(if look().animations { OPENING } else { 0 })
            .build();
        whole.append(&below);
        Self { whole, key: item.key.clone(), sign, control, is_written, parts, below }
    }

    fn update(&self, app: &Rc<App>, known: &Known) {
        self.is_written.set(true);
        self.control.show(app, &self.key, known);
        self.is_written.set(false);
        // It has its room in the line of the name, so that nothing moves when it comes.
        let is_waiting = known.is_waiting(&self.key) && !matches!(self.control, Control::Preview);
        set_text(&self.sign, if is_waiting { "Not in use yet" } else { "" });
        self.sign.set_opacity(f64::from(u8::from(is_waiting)));
        self.below.set_reveal_child(!self.parts.is_empty() && known.is_on(&self.key));
        self.parts.iter().for_each(|part| part.update(app, known));
    }
}

impl Control {
    fn new(app: &Rc<App>, item: &Item, is_written: &Rc<Cell<bool>>) -> Self {
        let (app, key, writes) = (Rc::clone(app), item.key.clone(), Rc::clone(is_written));
        let name = [gtk::accessible::Property::Label(&item.name)];
        match item.kind {
            Kind::Switch => {
                let switch = gtk::Switch::builder().valign(Align::Center).build();
                switch.update_property(&name);
                switch.connect_active_notify(move |switch| {
                    if !writes.get() {
                        choose(&app, &key, Value::Switch(switch.is_active()));
                    }
                });
                Self::Switch(switch)
            }
            Kind::One => {
                let list = gtk::DropDown::from_strings(&[]);
                list.set_valign(Align::Center);
                list.update_property(&name);
                let options = Rc::<RefCell<Vec<String>>>::default();
                let own = Rc::clone(&options);
                list.connect_selected_notify(move |list| {
                    let name = own.borrow().get(list.selected() as usize).cloned();
                    if let Some(name) = name.filter(|_| !writes.get()) {
                        choose(&app, &key, Value::Text(name));
                    }
                });
                Self::One(list, options)
            }
            Kind::Several => Self::Several(Wrap::new(8.0), RefCell::default()),
            Kind::Preview => Self::Preview,
        }
    }

    fn show(&self, app: &Rc<App>, key: &str, known: &Known) {
        match self {
            Self::Switch(switch) => switch.set_active(known.is_on(key)),
            Self::One(list, shown) => {
                let options = known.options(key);
                if *shown.borrow() != options {
                    let names: Vec<&str> = options.iter().map(String::as_str).collect();
                    list.set_model(Some(&gtk::StringList::new(&names)));
                }
                let at = options.iter().position(|name| name == known.text(key)).unwrap_or(0);
                shown.replace(options);
                list.set_selected(at as u32);
            }
            Self::Several(place, buttons) => {
                let options = known.options(key);
                if !buttons.borrow().iter().map(|(name, _)| name).eq(&options) {
                    buttons.take().into_iter().for_each(|(_, button)| button.unparent());
                    let new = options.into_iter().map(|name| {
                        let button = several(app, key, &name);
                        place.append(&button);
                        (name, button)
                    });
                    buttons.replace(new.collect());
                }
                for (name, button) in &*buttons.borrow() {
                    button.set_active(known.list(key).contains(name));
                }
            }
            Self::Preview => {}
        }
    }
}

/// One of the buttons of which more than one can be chosen.
fn several(app: &Rc<App>, key: &str, name: &str) -> gtk::ToggleButton {
    let button = gtk::ToggleButton::with_label(name);
    let (app, key, name) = (Rc::clone(app), key.to_string(), name.to_string());
    button.connect_clicked(move |button| {
        let Some(Value::List(list)) = chosen(&app).remove(&key) else { return };
        match turned(&list, &name) {
            Some(list) => choose(&app, &key, Value::List(list)),
            None => {
                button.set_active(true);
                app.tell("At least one has to stay", false);
            }
        }
    });
    button
}

fn preview(app: &Rc<App>, key: &str) -> gtk::Button {
    let (app, key) = (Rc::clone(app), key.to_string());
    let button = button("monitor", "Preview", &[], move || {
        if let Some(Value::Text(name)) = chosen(&app).remove(&key) {
            sheets::splash(&app, &name);
        }
    });
    button.set_valign(Align::Center);
    button
}
