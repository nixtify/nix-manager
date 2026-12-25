//! The rows of the settings. Each of them knows its value, shows it whenever it is different, and says so if the file
//! has something there that means nothing.

use std::{cell::RefCell, rc::Rc};

use gtk::{gdk, glib, prelude::*};

use super::super::{
    App,
    pane::Pane,
    widgets::{
        choice, column, describe, label, line, paragraph, px, segments, separator, set_class, set_narrow,
        set_text, toggle,
    },
};
use crate::config::Settings;

/// Where a value is in the settings, and what it is called in the file.
#[derive(Clone)]
pub struct Value<T> {
    pub key: &'static str,
    pub get: Rc<dyn Fn(&Settings) -> T>,
    pub set: Rc<dyn Fn(&mut Settings, T)>,
}

/// The value with this name. That way the name in the file is always the one of what is changed.
macro_rules! value {
    ($section:ident.$name:ident) => {
        Value {
            key: concat!(stringify!($section), ".", stringify!($name)),
            get: Rc::new(|settings| Clone::clone(&settings.$section.$name)),
            set: Rc::new(|settings, value| settings.$section.$name = value),
        }
    };
}
pub(super) use value;

impl<T: PartialEq> Value<T> {
    fn of(&self, app: &App) -> T {
        (self.get)(&app.settings.borrow())
    }

    /// Where the value stands in a list that has it.
    fn place(&self, app: &App, list: &[T]) -> usize {
        let value = self.of(app);
        list.iter().position(|one| *one == value).unwrap_or(0)
    }

    /// A control calls this also when it only shows what is there already.
    fn change(&self, app: &Rc<App>, to: T) {
        if self.of(app) != to {
            app.change(|settings| (self.set)(settings, to));
        }
    }
}

/// How something is said below the name of a setting.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Usual,
    /// Somebody has to do something, so that it counts.
    Waits,
    Wrong,
}

/// The words of a setting.
pub struct Words {
    widget: gtk::Box,
    text: gtk::Label,
    key: &'static str,
    usual: RefCell<(String, Tone)>,
}

impl Words {
    fn new(title: &str, text: &str, key: &'static str) -> Self {
        let widget = column(2.0);
        widget.set_hexpand(true);
        if !title.is_empty() {
            widget.append(&paragraph(title, &[]));
        }
        let words = paragraph("", &["caption"]);
        words.set_visible(false);
        widget.append(&words);
        Self { widget, text: words, key, usual: RefCell::new((text.into(), Tone::Usual)) }
    }

    /// What is said as long as the value is right and saved.
    pub fn set(&self, text: &str, tone: Tone) {
        self.usual.replace((text.into(), tone));
    }

    fn update(&self, app: &App) {
        let (mistakes, usual) = (app.mistakes.borrow(), self.usual.borrow());
        let mistake = mistakes.values.get(self.key);
        let mistake = mistake.map(|value| format!("“{value}” in the file means nothing"));
        let (text, tone) = if app.choices.borrow().typed.contains_key(self.key) {
            ("Press Enter to save", Tone::Waits)
        } else if let Some(mistake) = &mistake {
            (mistake.as_str(), Tone::Wrong)
        } else {
            (usual.0.as_str(), usual.1)
        };
        set_text(&self.text, text);
        // Once there was something to say, it keeps its line, so that nothing moves when the mistake is gone.
        if !text.is_empty() {
            self.text.set_visible(true);
        }
        set_class(&self.text, "accent", tone == Tone::Waits);
        set_class(&self.text, "bad", tone == Tone::Wrong);
    }
}

/// All rows of the page.
pub struct Rows {
    app: Rc<App>,
    updates: RefCell<Vec<Box<dyn Fn(&App)>>>,
}

impl Rows {
    pub fn new(app: &Rc<App>) -> Rc<Self> {
        Rc::new(Self { app: Rc::clone(app), updates: RefCell::default() })
    }

    /// Lets every control show what the settings say.
    pub fn update(&self) {
        self.updates.borrow().iter().for_each(|update| update(&self.app));
    }

    fn follow(&self, update: impl Fn(&App) + 'static) {
        self.updates.borrow_mut().push(Box::new(update));
    }
}

/// A pane with rows about one thing.
pub struct Group {
    pub pane: Pane,
    list: gtk::Box,
    rows: Rc<Rows>,
}

impl Group {
    pub fn new(rows: &Rc<Rows>, title: &str) -> Self {
        let (pane, list) = (Pane::new(title), column(0.0));
        list.add_css_class("rows");
        pane.add_row(&list);
        Self { pane, list, rows: Rc::clone(rows) }
    }

    pub fn add(&self, row: &impl IsA<gtk::Widget>) {
        if self.list.first_child().is_some() {
            self.list.append(&separator());
        }
        self.list.append(row);
    }

    /// A control with its words beside it, or above it where there is less room.
    pub fn row(
        &self,
        title: &str,
        text: &str,
        key: &'static str,
        control: &impl IsA<gtk::Widget>,
    ) -> Rc<Words> {
        let (row, words) = (line(16.0), Rc::new(Words::new(title, text, key)));
        row.add_css_class("setting");
        words.widget.set_valign(gtk::Align::Center);
        control.set_valign(gtk::Align::Center);
        control.upcast_ref::<gtk::Widget>().update_property(&[gtk::accessible::Property::Label(title)]);
        row.append(&words.widget);
        row.append(control);
        set_narrow(row.upcast_ref(), super::super::narrow());
        self.add(&row);
        let shown = Rc::clone(&words);
        self.rows.follow(move |app| shown.update(app));
        words
    }

    /// Buttons side by side, of which one is chosen.
    pub fn options<T: Copy + PartialEq + 'static>(
        &self,
        title: &str,
        text: &str,
        value: Value<T>,
        list: impl IntoIterator<Item = (impl AsRef<str>, T)>,
    ) -> Rc<Words> {
        let (names, values): (Vec<_>, Vec<T>) = list.into_iter().unzip();
        let names: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
        let (key, chosen) = (value.key, value.place(&self.rows.app, &values));
        let buttons = segments(&names, chosen, self.choosing(&value, &values));
        let shown = buttons.clone();
        self.rows.follow(move |app| {
            let chosen = shown.observe_children().item(value.place(app, &values) as u32);
            if let Some(button) = chosen.and_downcast::<gtk::ToggleButton>() {
                button.set_active(true);
            }
        });
        self.row(title, text, key, &buttons)
    }

    /// A list that opens, for many values.
    pub fn list<T: Copy + PartialEq + 'static>(
        &self,
        title: &str,
        text: &str,
        value: Value<T>,
        list: impl IntoIterator<Item = (impl AsRef<str>, T)>,
    ) {
        let (names, values): (Vec<_>, Vec<T>) = list.into_iter().unzip();
        let names: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
        let (key, chosen) = (value.key, value.place(&self.rows.app, &values));
        let list = choice(&names, chosen, self.choosing(&value, &values));
        let shown = list.clone();
        self.rows.follow(move |app| shown.set_selected(value.place(app, &values) as u32));
        self.row(title, text, key, &list);
    }

    /// Changes the value to the one at this place.
    fn choosing<T: Copy + PartialEq + 'static>(
        &self,
        value: &Value<T>,
        values: &[T],
    ) -> impl Fn(usize) + Clone + use<T> {
        let (app, value, values) = (Rc::clone(&self.rows.app), value.clone(), values.to_vec());
        move |at| {
            if let Some(chosen) = values.get(at) {
                value.change(&app, *chosen);
            }
        }
    }

    /// Pictures to choose from, with their names below.
    pub fn pictures<T: Copy + PartialEq + 'static>(
        &self,
        title: &str,
        value: Value<T>,
        list: impl IntoIterator<Item = (&'static str, T, gtk::Widget)>,
    ) {
        let (whole, row) = (column(8.0), line(10.0));
        row.set_homogeneous(true);
        let words = Words::new(title, "", value.key);
        whole.append(&words.widget);
        whole.append(&row);
        let mut buttons: Vec<(T, gtk::ToggleButton)> = Vec::new();
        for (name, own, picture) in list {
            let content = column(8.0);
            picture.set_hexpand(true);
            content.append(&picture);
            let words = label(name, &["caption"]);
            words.set_xalign(0.5);
            content.append(&words);
            let button = gtk::ToggleButton::builder()
                .child(&content)
                .css_classes(["sample"])
                .active(own == value.of(&self.rows.app))
                .build();
            button.set_group(buttons.first().map(|(_, first)| first));
            describe(&button, name);
            button.set_has_tooltip(false);
            let (app, changing) = (Rc::clone(&self.rows.app), value.clone());
            button.connect_toggled(move |button| {
                if button.is_active() {
                    changing.change(&app, own);
                }
            });
            row.append(&button);
            buttons.push((own, button));
        }
        self.add(&whole);
        self.rows.follow(move |app| {
            words.update(app);
            let chosen = value.of(app);
            if let Some((_, button)) = buttons.iter().find(|(own, _)| *own == chosen) {
                button.set_active(true);
            }
        });
    }

    pub fn switch(&self, title: &str, text: &str, value: Value<bool>) {
        let (app, key, changing) = (Rc::clone(&self.rows.app), value.key, value.clone());
        let control = toggle(value.of(&app), move |is_on| changing.change(&app, is_on));
        let shown = control.clone();
        self.rows.follow(move |app| shown.set_active(value.of(app)));
        self.row(title, text, key, &control);
    }

    pub fn field(&self, title: &str, text: &str, value: Value<String>) -> Rc<Field> {
        let entry = gtk::Entry::builder().width_request(px(230.0)).build();
        let words = self.row(title, text, value.key, &entry);
        let field = Rc::new(Field { entry, words, value });
        field.listen(&self.rows.app);
        let shown = Rc::clone(&field);
        self.rows.follow(move |app| shown.update(app));
        field
    }
}

/// A field that saves with Enter, because half a path is no path. What is typed there waits for that in
/// `Choices::typed`, wherever somebody goes in between.
pub struct Field {
    pub entry: gtk::Entry,
    pub words: Rc<Words>,
    value: Value<String>,
}

impl Field {
    fn listen(self: &Rc<Self>, app: &Rc<App>) {
        let key = self.value.key;
        let forget = |app: &App| app.choices.borrow_mut().typed.remove(key).is_some();
        let (field, typing) = (Rc::downgrade(self), Rc::clone(app));
        self.entry.connect_changed(move |entry| {
            let Some(field) = field.upgrade() else { return };
            let is_saved = entry.text().trim() == field.value.of(&typing);
            if is_saved {
                forget(&typing);
            } else {
                typing.choices.borrow_mut().typed.insert(key, entry.text().into());
            }
            set_class(entry, "unsaved", !is_saved);
            field.words.update(&typing);
        });
        let (field, saving) = (Rc::downgrade(self), Rc::clone(app));
        self.entry.connect_activate(move |entry| {
            if let Some(field) = field.upgrade()
                && forget(&saving)
            {
                field.value.change(&saving, entry.text().trim().into());
            }
        });
        let (field, app) = (Rc::downgrade(self), Rc::clone(app));
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| match field.upgrade() {
            // One step back before the window closes.
            Some(field) if key == gdk::Key::Escape && forget(&app) => {
                field.update(&app);
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        });
        self.entry.add_controller(keys);
    }

    fn update(&self, app: &App) {
        let typed = app.choices.borrow().typed.get(self.value.key).cloned();
        let text = typed.unwrap_or_else(|| self.value.of(app));
        if self.entry.text() != text {
            self.entry.set_text(&text);
        }
    }
}
