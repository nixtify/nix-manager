//! The screenshots of the chosen program, one at a time. A click makes it large for a moment.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk::{gdk, glib, prelude::*};

use super::{
    super::{
        App,
        widgets::{card, column, icon_button, label, line, named, set_text, whole_on_hover},
    },
    album::{Album, Sight, Viewer},
    choose,
    picture::{Picture, Room},
};
use crate::engine::pictures::{File, Shot};

/// The height of a picture on the page and the letters above it, and the same for a large one. Those of the server have
/// 423 pixels.
const SMALL: (f32, i32) = (340.0, 48);
const LARGE: (f32, i32) = (640.0, 100);

/// A frame around a picture. In its line are the words that belong to it, and the way to the others.
struct Frame {
    widget: gtk::Widget,
    title: gtk::Label,
    count: gtk::Label,
    turns: [gtk::Button; 2],
    picture: Picture,
    /// Why there is no picture.
    reason: gtk::Label,
}

impl Frame {
    fn new(app: &Rc<App>, (tall, letters): (f32, i32), hint: &str, press: impl Fn() + 'static) -> Self {
        let (title, count) = (label("", &["section", "words"]), label("", &["caption"]));
        // Long words do not make the frame wider than the picture.
        title.set_max_width_chars(letters);
        whole_on_hover(&title);
        let turn = |symbol: &str, hint: &str, by: isize| {
            let app = Rc::clone(app);
            let button = icon_button(symbol, hint, move || turn(&app, by));
            button.add_css_class("small");
            button
        };
        let turns = [turn("before", "The picture before", -1), turn("next", "The next picture", 1)];
        let aside = line(4.0);
        aside.add_css_class("turns");
        aside.append(&turns[0]);
        aside.append(&count);
        aside.append(&turns[1]);

        let (picture, reason) = (Picture::new(Room::Wide(tall), ""), label("", &["dim", "late"]));
        reason.set_halign(gtk::Align::Center);
        reason.set_valign(gtk::Align::Center);
        reason.set_can_target(false);
        let place = gtk::Overlay::builder().child(&picture).build();
        place.add_overlay(&reason);
        picture.set_cursor_from_name(Some("pointer"));
        picture.set_tooltip_text(Some(hint));
        picture.set_focusable(true);
        let press = Rc::new(press);
        let (click, pressed) = (gtk::GestureClick::new(), Rc::clone(&press));
        click.connect_released(move |_, _, _, _| pressed());
        picture.add_controller(click);
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            let is_press = matches!(key, gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space);
            if is_press {
                press();
            }
            if is_press { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        picture.add_controller(keys);
        let inside = card(0.0);
        inside.add_css_class("shot");
        inside.append(&place);
        let widget = named(&title, Some(aside.upcast_ref()), &inside);
        Self { widget, title, count, turns, picture, reason }
    }

    fn show(&self, shots: &[Shot], at: usize, album: &Album, is_soft: bool) {
        let Some(shot) = shots.get(at) else { return };
        let words = if shot.caption.is_empty() { "picture" } else { &shot.caption };
        set_text(&self.title, words);
        set_text(&self.count, &format!("{} / {}", at + 1, shots.len()));
        for turn in &self.turns {
            turn.set_visible(shots.len() > 1);
        }
        let (picture, reason) = match album.find(&shot.file) {
            Sight::Here(picture) => (Some(picture), ""),
            Sight::Coming => (None, "loading"),
            Sight::Missing => (None, "It does not load right now"),
        };
        self.picture.show(picture, is_soft);
        set_text(&self.reason, reason);
        self.reason.set_visible(!reason.is_empty());
    }
}

pub struct Gallery {
    pub widget: gtk::Widget,
    app: Rc<App>,
    album: Rc<Album>,
    frame: Frame,
    /// The one on top of the page.
    large: RefCell<Option<Frame>>,
    shots: RefCell<Vec<Shot>>,
    at: Cell<usize>,
}

/// Goes on to another picture. After the last one comes the first.
fn turn(app: &Rc<App>, by: isize) {
    choose(app, |choice| choice.picture += by);
}

impl Gallery {
    pub fn new(app: &Rc<App>, album: &Rc<Album>) -> Rc<Self> {
        let gallery = Rc::new_cyclic(|own: &std::rc::Weak<Self>| {
            let own = own.clone();
            let enlarge = move || {
                if let Some(own) = own.upgrade() {
                    own.enlarge();
                }
            };
            let frame = Frame::new(app, SMALL, "Show it large", enlarge);
            frame.widget.add_css_class("gallery");
            // It is as wide as its picture.
            frame.widget.set_halign(gtk::Align::Start);
            Self {
                widget: frame.widget.clone(),
                app: Rc::clone(app),
                album: Rc::clone(album),
                frame,
                large: RefCell::default(),
                shots: RefCell::default(),
                at: Cell::default(),
            }
        });
        album.add(&gallery);
        let album = Rc::clone(album);
        gallery.widget.connect_map(move |_| album.get());
        gallery
    }

    /// Shows one of these pictures. The number can go on for ever in both directions.
    pub fn show(&self, shots: &[Shot], number: isize) {
        self.widget.set_visible(!shots.is_empty());
        let is_other = *self.shots.borrow() != shots;
        if is_other {
            self.shots.replace(shots.to_vec());
        }
        let at = number.checked_rem_euclid(shots.len() as isize).unwrap_or(0) as usize;
        if self.at.replace(at) != at || is_other {
            self.write(!is_other);
            self.album.get();
        }
    }

    fn write(&self, is_soft: bool) {
        let (shots, at) = (self.shots.borrow(), self.at.get());
        for frame in [Some(&self.frame), self.large.borrow().as_ref()].into_iter().flatten() {
            frame.show(&shots, at, &self.album, is_soft);
        }
    }

    /// The arrow keys, as long as there is something to go through.
    pub fn press(&self, key: gdk::Key) -> bool {
        let by = match key {
            gdk::Key::Left => -1,
            gdk::Key::Right => 1,
            _ => return false,
        };
        let is_used = self.widget.is_mapped() && self.shots.borrow().len() > 1;
        if is_used {
            turn(&self.app, by);
        }
        is_used
    }

    fn enlarge(self: &Rc<Self>) {
        let app = Rc::clone(&self.app);
        let frame = Frame::new(&self.app, LARGE, "Close (Esc)", move || _ = app.close_sheet());
        let sheet = column(0.0);
        sheet.add_css_class("sheet");
        sheet.add_css_class("large");
        sheet.append(&frame.widget);
        frame.widget.set_vexpand(true);
        let keys = gtk::EventControllerKey::new();
        let own = Rc::clone(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            if own.press(key) { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        sheet.add_controller(keys);
        let own = Rc::clone(self);
        sheet.connect_unrealize(move |_| drop(own.large.take()));
        self.large.replace(Some(frame));
        self.write(false);
        self.app.open_sheet(&sheet, LARGE.0 * 16.0 / 9.0);
    }
}

impl Viewer for Gallery {
    /// The one that somebody sees, and those next to it, so that they are there with the next click.
    fn wanted(&self) -> Vec<File> {
        let (shots, at) = (self.shots.borrow(), self.at.get());
        if shots.is_empty() || !self.widget.is_mapped() {
            return Vec::new();
        }
        let near = [at, at + 1, at + shots.len() - 1].map(|at| shots[at % shots.len()].file.clone());
        near.to_vec()
    }

    fn look(&self) {
        self.write(true);
    }
}
