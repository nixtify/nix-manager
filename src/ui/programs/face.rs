//! The icon of a program. Its place is always the same, whether there is one or not.

use std::{cell::RefCell, rc::Rc};

use gtk::prelude::*;

use super::{
    album::{Album, Sight, Viewer},
    picture::{Picture, Room},
};
use crate::engine::pictures::File;

pub struct Face {
    pub widget: Picture,
    album: Rc<Album>,
    file: RefCell<Option<File>>,
}

impl Face {
    pub fn new(album: &Rc<Album>, side: f32) -> Rc<Self> {
        let widget = Picture::new(Room::Square(side), "box");
        widget.add_css_class("face");
        widget.set_valign(gtk::Align::Center);
        let face = Rc::new(Self { widget, album: Rc::clone(album), file: RefCell::default() });
        album.add(&face);
        // A page that nobody sees asks for nothing.
        let album = Rc::clone(album);
        face.widget.connect_map(move |_| album.get());
        face
    }

    pub fn show(&self, file: Option<&File>) {
        if self.file.borrow().as_ref() == file {
            return;
        }
        self.file.replace(file.cloned());
        self.turn(false);
        self.album.get();
    }

    /// What arrives while somebody looks comes up softly. A row that shows another program now is that at once.
    fn turn(&self, is_soft: bool) {
        let sight = self.file.borrow().as_ref().map(|file| self.album.find(file));
        let picture = match sight {
            Some(Sight::Here(picture)) => Some(picture),
            _ => None,
        };
        self.widget.show(picture, is_soft);
    }
}

impl Viewer for Face {
    fn wanted(&self) -> Vec<File> {
        self.file.borrow().iter().filter(|_| self.widget.is_mapped()).cloned().collect()
    }

    fn look(&self) {
        self.turn(true);
    }
}
