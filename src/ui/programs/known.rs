//! What the page knows about packages: the list of all of them, what is in the system, and what a search has found. All of
//! it is read on another thread, and what was known before stays until then.

use std::{
    cell::{Cell, Ref, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use gtk::glib;

use super::super::{
    App,
    page::{Page, What},
    widgets::background,
};
use crate::engine::{
    explain::Problem,
    index::{Found, Index},
    listfile::plain_name,
    pictures::{Look, Pictures},
    preview,
    store::Packages,
};

/// Somebody who types is faster than this between two letters.
const PAUSE: Duration = Duration::from_millis(120);

#[derive(Default)]
pub struct State {
    pub index: Option<Arc<Index>>,
    pub count: usize,
    /// The programs that somebody has, by their name in a list.
    pub known: HashMap<String, Found>,
    asked: HashSet<String>,
    /// What was found last, and the words for that.
    pub found: Option<(String, Vec<Found>)>,
    /// Why there is no list.
    pub problem: Option<Problem>,
    /// Which programs have icons and screenshots, unless nobody wants to see them.
    pub pictures: Option<Arc<Pictures>>,
    /// Why there are no pictures, or only old ones.
    pub no_pictures: Option<Problem>,
}

impl State {
    pub fn look(&self, found: &Found) -> Option<&Look> {
        self.pictures.as_ref()?.of(found.entry().attribute)
    }
}

pub struct Knowledge {
    app: Rc<App>,
    state: RefCell<State>,
    sought: RefCell<String>,
    is_reading: Cell<bool>,
    /// Somebody wanted to look again while it was reading.
    is_late: Cell<bool>,
    is_fetching: Cell<bool>,
    /// The list of packages that somebody has asked for pictures of. They are asked for once.
    pictured: RefCell<String>,
    /// Grows with every letter, so that a slow answer never replaces a newer one.
    turn: Cell<u32>,
}

/// What one look has found.
struct News {
    index: Option<Arc<Index>>,
    count: usize,
    known: HashMap<String, Found>,
    asked: HashSet<String>,
}

fn is_same<T>(one: &Option<Arc<T>>, other: &Option<Arc<T>>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => Arc::ptr_eq(one, other),
        (one, other) => one.is_none() && other.is_none(),
    }
}

impl Knowledge {
    pub fn new(app: &Rc<App>) -> Rc<Self> {
        Rc::new(Self {
            app: Rc::clone(app),
            state: RefCell::default(),
            sought: RefCell::default(),
            is_reading: Cell::default(),
            is_late: Cell::default(),
            is_fetching: Cell::default(),
            pictured: RefCell::default(),
            turn: Cell::default(),
        })
    }

    pub fn now(&self) -> Ref<'_, State> {
        self.state.borrow()
    }

    pub fn is_fetching(&self) -> bool {
        self.is_fetching.get()
    }

    /// Looks again, because there can be a newer list or other programs.
    pub fn refresh(self: &Rc<Self>, names: HashSet<String>) {
        if self.is_reading.replace(true) {
            self.is_late.set(true);
            return;
        }
        let (channel, before) = (self.app.channel(), self.state.borrow().index.clone());
        let has_all = self.state.borrow().asked.is_superset(&names);
        let needs_system = self.app.slow.borrow().installed.is_none();
        let wants_pictures = self.app.settings.borrow().programs.pictures;
        let own = Rc::clone(self);
        background(
            move || {
                let index = Index::recall(&channel);
                let news = (!is_same(&before, &index) || !has_all).then(|| News {
                    count: index.as_ref().map_or(0, |index| index.count()),
                    known: index.as_ref().map(|index| index.pick(&names)).unwrap_or_default(),
                    // Without a list, nobody was asked.
                    asked: if index.is_some() { names } else { HashSet::new() },
                    index,
                });
                let pictures = wants_pictures.then(|| Pictures::recall(&channel)).flatten();
                Ok((news, pictures, needs_system.then(preview::installed).transpose()?))
            },
            move |result| {
                own.is_reading.set(false);
                match result {
                    Ok((news, pictures, installed)) => {
                        own.learn(news, pictures, installed);
                        if wants_pictures {
                            own.fetch_pictures();
                        }
                    }
                    Err(error) => own.app.tell(format!("Cannot look into your system: {error}"), true),
                }
                if own.is_late.take() {
                    own.app.changed_on(&[Page::Programs], What::CHOICE);
                }
            },
        );
    }

    fn learn(
        self: &Rc<Self>,
        news: Option<News>,
        pictures: Option<Arc<Pictures>>,
        installed: Option<Packages>,
    ) {
        let has_same_pictures = is_same(&self.state.borrow().pictures, &pictures);
        if news.is_none() && installed.is_none() && has_same_pictures {
            return;
        }
        self.state.borrow_mut().pictures = pictures;
        if let Some(installed) = installed {
            self.app.slow.borrow_mut().installed = Some(Arc::new(installed));
        }
        if let Some(News { index, count, known, asked }) = news {
            let is_new = {
                let mut state = self.state.borrow_mut();
                let (is_new, before) = (index.is_some(), std::mem::take(&mut *state));
                *state = State { index, count, known, asked, problem: None, ..before };
                is_new
            };
            if is_new {
                self.search();
            }
        }
        self.tell();
    }

    /// What the index says about a program, by its name in a list.
    pub fn about(&self, name: &str) -> Option<Found> {
        let state = self.state.borrow();
        let is_it = |found: &&Found| plain_name(found.entry().attribute).as_deref() == Some(name);
        let results = || state.found.as_ref()?.1.iter().find(is_it);
        let found = state.known.get(name).or_else(results).cloned();
        drop(state);
        // The results are gone with the next letter.
        found.inspect(|found| self.keep(name, found))
    }

    /// The next look would find it too, but later.
    fn keep(&self, name: &str, found: &Found) {
        self.state.borrow_mut().known.insert(name.into(), found.clone());
    }

    /// Looks for something else. Nothing happens if it is the same.
    pub fn seek(self: &Rc<Self>, words: &str) {
        if self.sought.replace(words.into()) != words {
            self.search();
        }
    }

    fn search(self: &Rc<Self>) {
        let turn = self.turn.get().wrapping_add(1);
        self.turn.set(turn);
        let words = self.sought.borrow().clone();
        if words.trim().is_empty() {
            self.state.borrow_mut().found = None;
            return;
        }
        if self.state.borrow().index.is_none() {
            if !self.is_reading.get() {
                self.fetch();
            }
            return;
        }
        let own = Rc::clone(self);
        glib::timeout_add_local_once(PAUSE, move || {
            let index = own.state.borrow().index.clone();
            let Some(index) = index.filter(|_| own.turn.get() == turn) else { return };
            background(
                move || Ok((index.find(&words), words)),
                move |found| {
                    if own.turn.get() == turn {
                        let mut state = own.state.borrow_mut();
                        match found {
                            Ok((found, words)) => state.found = Some((words, found)),
                            Err(error) => state.problem = Some(Problem::of(&error)),
                        }
                        drop(state);
                        own.tell();
                    }
                },
            );
        });
    }

    /// Downloads the list of all packages, because there is none yet.
    pub fn fetch(self: &Rc<Self>) {
        if self.is_fetching.replace(true) {
            return;
        }
        self.state.borrow_mut().problem = None;
        let (channel, own) = (self.app.channel(), Rc::clone(self));
        background(
            move || Index::update(&channel).map(drop),
            move |result| {
                own.is_fetching.set(false);
                match result {
                    // The next look finds it.
                    Ok(()) => own.app.changed_on(&[Page::Programs], What::CHOICE),
                    Err(error) => {
                        own.state.borrow_mut().problem = Some(Problem::of(&error));
                        own.tell();
                    }
                }
            },
        );
    }

    /// Finds out which programs have pictures, if the list of packages is a newer one. The old answer stays until then,
    /// and also if there is no new one.
    fn fetch_pictures(self: &Rc<Self>) {
        let revision = {
            let state = self.state.borrow();
            let Some(index) = &state.index else { return };
            if state.pictures.as_ref().is_some_and(|pictures| pictures.is_for(&index.revision)) {
                return;
            }
            index.revision.clone()
        };
        if self.pictured.replace(revision.clone()) == revision {
            return;
        }
        let (channel, own) = (self.app.channel(), Rc::clone(self));
        background(
            move || Pictures::update(&channel, &revision),
            move |result| {
                own.state.borrow_mut().no_pictures = result.err().map(|error| Problem::of(&error));
                // The next look finds them.
                own.app.changed_on(&[Page::Programs], What::CHOICE);
            },
        );
    }

    /// Asks once more for what did not come.
    pub fn try_again(&self) {
        if self.state.borrow_mut().no_pictures.take().is_some() {
            self.pictured.take();
        }
    }

    fn tell(&self) {
        self.app.changed_on(&[Page::Programs], What::PREVIEW);
    }
}
