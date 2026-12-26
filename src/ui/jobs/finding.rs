//! Finding out what there is: the system, what is new, and how much room everything takes.

use std::{rc::Rc, sync::Arc};

use anyhow::Result;
use gtk::glib;

use super::super::{
    App,
    data::Data,
    page::{Page, What},
    widgets::background,
};
use crate::{
    engine::{
        self, check::Check, draft::Draft, explain::Problem, index::Index, lock::Origin, place, pull,
        usage::Store,
    },
    util,
};

/// The pages that say how much room something takes.
const WEIGHED: [Page; 3] = [Page::Overview, Page::Generations, Page::Storage];

impl App {
    /// Reads everything that can be read quickly. At the start, it may also look for updates.
    pub(in crate::ui) fn load(self: &Rc<Self>, may_check: bool) {
        if self.busy.loading.replace(true) {
            // What is being read now can be from before the change that somebody asks for.
            self.busy.load_again.set(true);
            return;
        }
        let settings = self.settings.borrow().clone();
        let app = Rc::clone(self);
        let is_start = !self.data.borrow().is_loaded;
        background(
            move || {
                let left = engine::pick_up();
                Ok((Data::load(&settings), left.filter(|_| is_start)))
            },
            move |result| {
                app.busy.loading.set(false);
                let (data, left) = match result {
                    Ok(found) => found,
                    Err(error) => {
                        return app.tell(format!("The state of the system cannot be read: {error}"), true);
                    }
                };
                app.put(data);
                if app.busy.load_again.take() {
                    app.load(may_check);
                    return;
                }
                if let Some(left) = left {
                    app.tell(left, true);
                }
                let wants_check = {
                    let data = app.data.borrow();
                    app.settings.borrow().updates.check && !data.check.is_fresh() && !data.inputs.is_empty()
                };
                if may_check && wants_check {
                    app.check();
                } else {
                    app.look_ahead();
                }
            },
        );
    }

    fn put(self: &Rc<Self>, mut data: Data) {
        if self.data.borrow().is_loaded {
            // The file has it only for the next start, and can be older than what is known here.
            data.usage = self.data.borrow().usage.clone();
        }
        let running = |data: &Data| data.running().map(|one| one.path.clone());
        let is_other_system = running(&data) != running(&self.data.borrow());
        if is_other_system {
            self.slow.borrow_mut().installed = None;
            self.preview.replace(None);
        }
        if data.generations != self.data.borrow().generations {
            self.slow.borrow_mut().store = None;
            self.busy.unreadable.replace(None);
            self.differences.borrow_mut().clear();
            let exists = |number: &u32| data.generations.iter().any(|one| one.number == *number);
            self.choices.borrow_mut().marked.retain(exists);
        }
        let is_other_place = data.place != self.data.borrow().place;
        self.data.replace(data);
        if is_other_place && let Some(place) = &self.data.borrow().place {
            self.choices.borrow_mut().draft = Draft::recall(place);
        }
        self.settle_draft();
        self.refresh();
    }

    /// Asks all sources for their newest version.
    pub(in crate::ui) fn check(self: &Rc<Self>) {
        if self.busy.checking.replace(true) {
            return;
        }
        self.stop_looking_ahead();
        self.refresh();
        let (place, mut origins, channels) = {
            let data = self.data.borrow();
            let origins: Vec<Origin> = data.watched().map(|input| input.origin.clone()).collect();
            let channels = data.channels(self.settings.borrow().programs.address().as_deref());
            (data.place.clone(), origins, channels)
        };
        origins.extend(self.data.borrow().programs.iter().map(|one| one.origin.clone()));
        let app = Rc::clone(self);
        background(
            move || {
                std::thread::scope(|scope| {
                    let commits = scope.spawn(|| place.as_ref().map_or(Ok(()), pull::fetch));
                    // The lists take the longest, and everything else can be shown without them.
                    let check = Check::run(&origins);
                    let commits = commits.join().unwrap_or(Ok(()));
                    Ok((check, channels, commits))
                })
            },
            move |result| {
                let (check, channels, commits) = match result {
                    Ok(found) => found,
                    Err(error) => {
                        app.busy.checking.set(false);
                        app.tell(format!("Nobody could be asked: {error}"), true);
                        app.refresh();
                        return;
                    }
                };
                if !check.has_answers() && !check.failed.is_empty() {
                    app.busy.checking.set(false);
                    app.tell("No answer from any source. Is there a connection to the internet?", true);
                    app.load(false);
                    return;
                }
                if let Err(error) = commits {
                    let title = Problem::of(&error).title;
                    app.tell(
                        format!("Whether your configuration has new commits is not known. {title}"),
                        false,
                    );
                }
                app.fetch_lists(channels);
            },
        );
    }

    fn fetch_lists(self: &Rc<Self>, channels: Vec<String>) {
        self.busy.checking.set(false);
        self.load(false);
        let app = Rc::clone(self);
        background(
            move || {
                // One that does not work does not keep the others from it.
                let results: Vec<Result<()>> =
                    channels.iter().map(|channel| Index::update(channel).map(drop)).collect();
                results.into_iter().collect::<Result<()>>()
            },
            // What is new for the programs depends on these lists, and so does the guess.
            move |result| {
                app.forget_guess();
                if let Err(error) = result {
                    let title = Problem::of(&error).title;
                    app.tell(format!("The list of packages is an old one. {title}"), false);
                }
                app.load(false);
            },
        );
    }

    /// Reads the whole store, to know what takes how much room. After a failure it waits until somebody asks again.
    pub(in crate::ui) fn weigh(self: &Rc<Self>) {
        if !self.data.borrow().is_loaded
            || self.slow.borrow().store.is_some()
            || self.busy.unreadable.borrow().is_some()
            || self.busy.weighing.replace(true)
        {
            return;
        }
        let list = self.data.borrow().generations.clone();
        self.weigh_with(move || Store::read(&list));
    }

    /// The same for a store of which is known what is different, which only takes a moment.
    pub(in crate::ui) fn weigh_changed(
        self: &Rc<Self>,
        change: impl FnOnce(&Store) -> Store + Send + 'static,
    ) {
        let store = self.slow.borrow().store.clone();
        match store {
            Some(store) if !self.busy.weighing.replace(true) => self.weigh_with(move || Ok(change(&store))),
            _ => self.weigh_again(),
        }
    }

    fn weigh_with(self: &Rc<Self>, find: impl FnOnce() -> Result<Store> + Send + 'static) {
        let app = Rc::clone(self);
        // Later, because a page may ask for this while it is brought in line.
        glib::idle_add_local_once(move || app.changed_on(&WEIGHED, What::DATA));
        let before = self.data.borrow().usage.before;
        let app = Rc::clone(self);
        background(
            move || {
                let store = find()?;
                let mut usage = store.usage();
                usage.follow(before);
                let _ = place::remember(&place::cache("usage.json"), &usage);
                util::give_back();
                Ok((Arc::new(store), usage))
            },
            move |result| {
                app.busy.weighing.set(false);
                if app.busy.is_outdated.take() {
                    return app.weigh_again();
                }
                match result {
                    Ok((store, usage)) => {
                        app.slow.borrow_mut().store = Some(store);
                        app.data.borrow_mut().usage = usage;
                    }
                    Err(error) => _ = app.busy.unreadable.replace(Some(Problem::of(&error))),
                }
                app.changed_on(&WEIGHED, What::DATA);
            },
        );
    }

    /// The store has changed, so what was known about it is old.
    pub(in crate::ui) fn weigh_again(self: &Rc<Self>) {
        self.slow.borrow_mut().store = None;
        self.busy.unreadable.replace(None);
        self.busy.is_outdated.set(self.busy.weighing.get());
        self.weigh();
    }
}
