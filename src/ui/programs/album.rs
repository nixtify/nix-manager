//! The pictures that somebody can see right now. They come from the disk, or from the internet if nobody has seen them
//! before. What is out of sight again by then is not asked for.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use gtk::{gdk, glib, prelude::*};

use super::{super::widgets::background, pixels};
use crate::engine::{
    explain::guarded,
    pictures::{self, File},
};

/// Somebody who scrolls past something does not want to see it.
const PAUSE: Duration = Duration::from_millis(200);
/// So long nobody is asked again after there was no answer.
const REST: Duration = Duration::from_secs(120);
/// Bytes of all pictures that are kept in the memory although nobody sees them.
const KEPT: usize = 48_000_000;

/// Something that shows pictures.
pub trait Viewer {
    /// Those that it shows or is about to show, the most important one first.
    fn wanted(&self) -> Vec<File>;

    /// Some more have arrived.
    fn look(&self);
}

pub enum Sight {
    Here(gdk::Texture),
    /// It is on its way.
    Coming,
    /// It does not come, or not soon.
    Missing,
}

#[derive(Default)]
pub struct Album {
    /// Nothing for a file that is no picture, or that the server does not have.
    known: RefCell<HashMap<File, Option<gdk::Texture>>>,
    /// They are not on the disk.
    away: RefCell<HashSet<File>>,
    viewers: RefCell<Vec<Weak<dyn Viewer>>>,
    is_busy: Cell<bool>,
    rests: Cell<Option<Instant>>,
}

impl Album {
    /// It asks this one for as long as it lives.
    pub fn add(&self, viewer: &Rc<impl Viewer + 'static>) {
        let viewer: Weak<dyn Viewer> = Rc::downgrade(viewer) as Weak<dyn Viewer>;
        self.viewers.borrow_mut().push(viewer);
    }

    pub fn find(&self, file: &File) -> Sight {
        match self.known.borrow().get(file) {
            Some(Some(picture)) => Sight::Here(picture.clone()),
            Some(None) => Sight::Missing,
            None if self.is_resting() && self.away.borrow().contains(file) => Sight::Missing,
            None => Sight::Coming,
        }
    }

    /// Gets what somebody wants to see and does not have.
    pub fn get(self: &Rc<Self>) {
        if self.is_busy.replace(true) {
            return;
        }
        let own = Rc::clone(self);
        // Many can ask for this at once.
        glib::idle_add_local_once(move || own.go_on());
    }

    /// Asks again for what did not come before.
    pub fn try_again(self: &Rc<Self>) {
        self.rests.take();
        self.get();
    }

    fn is_resting(&self) -> bool {
        self.rests.get().is_some_and(|end| Instant::now() < end)
    }

    fn missing(&self) -> Vec<File> {
        self.viewers.borrow_mut().retain(|viewer| viewer.strong_count() > 0);
        let viewers: Vec<_> = self.viewers.borrow().iter().filter_map(Weak::upgrade).collect();
        let known = self.known.borrow();
        let mut seen = HashSet::new();
        viewers
            .iter()
            .flat_map(|viewer| viewer.wanted())
            .filter(|file| !known.contains_key(file) && seen.insert(file.clone()))
            .collect()
    }

    fn go_on(self: &Rc<Self>) {
        let (away, near): (Vec<File>, Vec<File>) = {
            let away = self.away.borrow();
            self.missing().into_iter().partition(|file| away.contains(file))
        };
        if !near.is_empty() {
            return self.read(near);
        }
        if away.is_empty() || self.is_resting() {
            self.is_busy.set(false);
            return;
        }
        let own = Rc::clone(self);
        glib::timeout_add_local_once(PAUSE, move || {
            let away: Vec<File> = own.missing().into_iter().take(pictures::GROUP).collect();
            if away.is_empty() { own.is_busy.set(false) } else { own.fetch(away) }
        });
    }

    fn read(self: &Rc<Self>, files: Vec<File>) {
        let own = Rc::clone(self);
        background(
            move || Ok(open(files)),
            move |result| {
                let Ok((here, away)) = result else { return own.is_busy.set(false) };
                own.away.borrow_mut().extend(away);
                own.keep(here);
                own.go_on();
            },
        );
    }

    fn fetch(self: &Rc<Self>, files: Vec<File>) {
        let own = Rc::clone(self);
        background(
            move || {
                let answer = pictures::fetch(&files);
                Ok((open(files), answer.is_ok()))
            },
            move |result| {
                let Ok(((mut here, gone), is_there)) = result else { return own.is_busy.set(false) };
                if is_there {
                    here.extend(gone.into_iter().map(|file| (file, None)));
                } else {
                    own.rests.set(Some(Instant::now() + REST));
                }
                own.keep(here);
                own.go_on();
            },
        );
    }

    fn keep(&self, pictures: Vec<(File, Option<gdk::Texture>)>) {
        let viewers: Vec<_> = self.viewers.borrow().iter().filter_map(Weak::upgrade).collect();
        {
            let mut known = self.known.borrow_mut();
            known.extend(pictures);
            let size = |texture: &gdk::Texture| 4 * (texture.width() * texture.height()) as usize;
            if known.values().flatten().map(size).sum::<usize>() > KEPT {
                let wanted: HashSet<File> = viewers.iter().flat_map(|viewer| viewer.wanted()).collect();
                known.retain(|file, picture| picture.is_none() || wanted.contains(file));
            }
        }
        viewers.iter().for_each(|viewer| viewer.look());
    }
}

/// Reads files from the disk, and says which of them are not there. A mistake in one of them does not take the others
/// along.
fn open(files: Vec<File>) -> (Vec<(File, Option<gdk::Texture>)>, Vec<File>) {
    let (mut here, mut away) = (Vec::new(), Vec::new());
    for file in files {
        match pictures::read(&file) {
            Some(bytes) => {
                let picture = guarded(|| pixels::texture(file.kind(), &bytes)).ok();
                here.push((file, picture));
            }
            None => away.push(file),
        }
    }
    (here, away)
}
