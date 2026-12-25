//! What the panes of all devices have in common: the number of now in the line of the title, which says more about what is
//! under the mouse, and a click that makes the pane larger.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk::prelude::*;

use super::picture::{Drawing, Picture};
use crate::ui::{
    pane::Pane,
    widgets::{
        clear, column, describe, icon_button, label, line, px, set_class, set_text, small_icon,
        whole_on_hover,
    },
};

/// Below this width, only the shortest words fit beside the title.
const TIGHT: f32 = 220.0;

/// What stands in the line of the title.
#[derive(Clone, Default, PartialEq)]
pub struct Figure {
    /// How warm it is, in words, and whether that is too much.
    pub heat: Option<(String, bool)>,
    pub now: String,
    /// The same with fewer letters, for a pane without room.
    pub short: String,
    /// Nothing happens, so nobody has to look here.
    pub is_quiet: bool,
}

/// The sign in the title of a pane that makes it larger, or small again.
pub struct Grow {
    pub button: gtk::Button,
    /// What there is to see when it is large.
    more: String,
}

impl Grow {
    pub fn new(more: String, turn: impl Fn() + 'static) -> Self {
        let button = icon_button("expand", "", turn);
        button.set_css_classes(&["icon", "small", "grow"]);
        let grow = Self { button, more };
        grow.set(false);
        grow
    }

    pub fn set(&self, is_large: bool) {
        self.button.set_child(Some(&small_icon(if is_large { "shrink" } else { "expand" })));
        describe(&self.button, if is_large { "Make it small again (Esc)" } else { &self.more });
    }
}

pub struct Device {
    pub pane: Pane,
    /// Everything that is only there while the pane is large, and only while it is small.
    parts: RefCell<Vec<(gtk::Widget, bool)>>,
    heat: gtk::Label,
    now: gtk::Label,
    grow: Grow,
    shows: RefCell<Figure>,
    is_tight: Cell<bool>,
    is_large: Cell<bool>,
    /// Whether the title says something about what is under the mouse.
    is_pointed: Cell<bool>,
}

impl Device {
    /// `name` is the title, and `more` says what a click shows. `turn` runs when somebody wants it larger, or small again.
    pub fn new(name: &str, more: &str, turn: impl Fn() + Clone + 'static) -> Rc<Self> {
        let pane = Pane::new(name);
        pane.add_css_class("device");
        pane.set_cursor_from_name(Some("pointer"));
        let (aside, heat, now) = (line(10.0), label("", &["figure-heat"]), label("", &["figure-now"]));
        for text in [&heat, &now] {
            text.set_ellipsize(gtk::pango::EllipsizeMode::None);
            aside.append(text);
        }
        let grow = Grow::new(more.into(), turn.clone());
        aside.append(&grow.button);
        pane.set_aside(&aside);
        let click = gtk::GestureClick::new();
        click.connect_released(move |_, _, _, _| turn());
        pane.add_controller(click);
        Rc::new(Self {
            pane,
            parts: RefCell::default(),
            heat,
            now,
            grow,
            shows: RefCell::default(),
            is_tight: Cell::default(),
            is_large: Cell::default(),
            is_pointed: Cell::default(),
        })
    }

    /// Puts something into the pane, with as much room below it as there is above.
    pub fn fill(&self, inside: &impl IsA<gtk::Widget>) {
        inside.set_margin_bottom(px(8.0));
        self.pane.add_row(inside);
    }

    /// Adds something that is only there while the pane is large, or only while it is not.
    pub fn add(&self, part: &impl IsA<gtk::Widget>, is_for_large: bool) {
        part.set_visible(is_for_large == self.is_large.get());
        self.parts.borrow_mut().push((part.clone().upcast(), is_for_large));
    }

    pub fn is_large(&self) -> bool {
        self.is_large.get()
    }

    pub fn set_large(&self, is_large: bool) {
        if self.is_large.replace(is_large) == is_large {
            return;
        }
        for (part, is_for_large) in &*self.parts.borrow() {
            part.set_visible(*is_for_large == is_large);
        }
        set_class(&self.pane, "large", is_large);
        self.grow.set(is_large);
        self.show_figure();
    }

    pub fn set(&self, figure: Figure) {
        if self.shows.replace(figure.clone()) != figure {
            self.show_figure();
        }
    }

    fn show_figure(&self) {
        if self.is_pointed.get() {
            return;
        }
        let shows = self.shows.borrow();
        let is_tight = self.is_tight.get();
        let heat = shows.heat.as_ref().filter(|_| !is_tight);
        self.heat.set_visible(heat.is_some());
        if let Some((text, is_hot)) = heat {
            set_text(&self.heat, text);
            set_class(&self.heat, "bad", *is_hot);
        }
        let is_short = is_tight && !shows.short.is_empty();
        set_text(&self.now, if is_short { &shows.short } else { &shows.now });
        set_class(&self.now, "idle", shows.is_quiet);
        self.grow.button.set_visible(!is_tight);
    }

    /// A picture of this device. What it says about the place under the mouse stands in the title for as long as the mouse
    /// is there.
    pub fn picture<D: Drawing>(self: &Rc<Self>, drawing: D, least: f32) -> Rc<Picture<D>> {
        let device = Rc::downgrade(self);
        Picture::new(drawing, least, move |said| {
            let Some(device) = device.upgrade() else { return };
            device.is_pointed.set(said.is_some());
            match said {
                Some(text) => {
                    device.heat.set_visible(false);
                    set_class(&device.now, "idle", false);
                    set_text(&device.now, &text);
                }
                None => device.show_figure(),
            }
        })
    }

    /// Takes notice of how much room there is. It is asked while the window is being laid out, when nothing can change.
    pub fn follow<D: Drawing>(self: &Rc<Self>, picture: &Picture<D>, fit: impl Fn(i32) + 'static) {
        let device = Rc::downgrade(self);
        picture.when_resized(move |_| {
            let Some(device) = device.upgrade() else { return };
            let width = device.pane.width();
            if device.is_tight.replace(width < px(TIGHT)) != (width < px(TIGHT)) {
                device.show_figure();
            }
            fit(width);
        });
    }
}

/// A word and its number above a picture, for one of several in the same pane.
pub struct Caption {
    pub widget: gtk::Box,
    name: gtk::Label,
    number: gtk::Label,
}

impl Caption {
    pub fn new(name: &str) -> Self {
        let (widget, name, number) = (line(8.0), label(name, &["quiet"]), label("", &["number"]));
        name.set_hexpand(true);
        whole_on_hover(&name);
        number.set_ellipsize(gtk::pango::EllipsizeMode::None);
        widget.add_css_class("captioned");
        widget.append(&name);
        widget.append(&number);
        Self { widget, name, number }
    }

    pub fn set(&self, name: &str, number: &str, is_hot: bool) {
        set_text(&self.name, name);
        set_text(&self.number, number);
        set_class(&self.number, "bad", is_hot);
    }
}

/// Rows of which there can be more or fewer the next time.
pub struct Captions {
    pub widget: gtk::Box,
    rows: RefCell<Vec<Caption>>,
}

impl Captions {
    pub fn new() -> Self {
        let widget = column(0.0);
        widget.set_visible(false);
        Self { widget, rows: RefCell::default() }
    }

    pub fn set(&self, all: &[(String, String, bool)]) {
        let mut rows = self.rows.borrow_mut();
        if rows.len() != all.len() {
            clear(&self.widget);
            *rows = all.iter().map(|_| Caption::new("")).collect();
            rows.iter().for_each(|row| self.widget.append(&row.widget));
            self.widget.set_visible(!all.is_empty());
        }
        for (row, (name, number, is_hot)) in rows.iter().zip(all) {
            row.set(name, number, *is_hot);
        }
    }
}
