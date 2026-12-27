//! The left side of the page: the search, the filters, and the list with what somebody has or with what was found.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gtk::{glib, prelude::*};

use super::{
    super::{
        App,
        list::List,
        pane::Pane,
        seek::Seek,
        widgets::{button, column, empty, label, line, set_text, spinner, strip},
        words,
    },
    acts::Acts,
    album::Album,
    choose,
    known::Knowledge,
    rows::{Line, Start},
};
use crate::{
    engine::explain::Problem,
    view::programs::{self, Filter, Item, Key, Row, Sources},
};

/// How many results are listed. A better word helps more than a longer list.
const RESULTS: usize = 500;
/// Between what was found and choosing the first of it.
const PAUSE: Duration = Duration::from_millis(180);

/// Why the list is empty.
#[derive(Clone, Debug, PartialEq)]
enum Reason {
    Waiting(&'static str),
    Nobody,
    NotFound(String),
    Broken(Problem),
}

pub struct Listing {
    pub pane: Pane,
    /// The filters, or how much was found.
    aside: gtk::Box,
    pub list: Rc<List<Line>>,
    app: Rc<App>,
    known: Rc<Knowledge>,
    seek: Seek,
    /// Somebody has typed something, and what was found for that is not chosen yet.
    is_typed: Rc<Cell<bool>>,
    /// The first hit, until it is chosen.
    first: Rc<RefCell<Option<Key>>>,
    chips: gtk::Box,
    filters: [(Filter, gtk::ToggleButton); 4],
    count: gtk::Label,
    /// What the list was made for last.
    shown: RefCell<(String, Filter)>,
    reason: RefCell<Option<Reason>>,
}

/// Shows this program beside the list.
fn take(app: &Rc<App>, key: Key) {
    choose(app, |choice| choice.take(key));
}

impl Listing {
    pub fn new(app: &Rc<App>, known: &Rc<Knowledge>, album: &Rc<Album>, acts: &Rc<Acts>) -> Self {
        let pane = Pane::new("Programs");
        let (aside, chips, count) = (line(0.0), line(2.0), label("", &["dim"]));
        chips.add_css_class("filters");
        let filters = Filter::ALL.map(|filter| {
            let chip = gtk::ToggleButton::builder().tooltip_text(filter.hint()).css_classes(["all"]).build();
            let app = Rc::clone(app);
            chip.connect_clicked(move |_| choose(&app, |choice| choice.filter = filter));
            chips.append(&chip);
            (filter, chip)
        });
        let chips_place = strip(&chips);
        chips.bind_property("visible", &chips_place, "visible").sync_create().build();
        aside.append(&chips_place);
        aside.append(&count);
        pane.set_aside(&aside);
        let is_typed = Rc::new(Cell::new(false));
        let (typing, typed) = (Rc::clone(app), Rc::clone(&is_typed));
        let first: Rc<RefCell<Option<Key>>> = Rc::default();
        let other = Rc::clone(&first);
        let seek = Seek::new("Search all packages", move |text| {
            // The window writes here as well, when it shows what was looked for before.
            if typing.choices.borrow().programs.sought != text {
                typed.set(true);
                other.take();
                choose(&typing, |choice| choice.sought = text.into());
            }
        });
        pane.add_row(&seek.widget);
        let (starting, working, album) = (Rc::clone(acts), Rc::clone(app), Rc::clone(album));
        let start: Start = Rc::new(move |key| starting.start(key));
        let can_start: Rc<dyn Fn() -> bool> = Rc::new(move || !working.is_working());
        let list = Rc::new(List::new(0.0, 1, move || Line::new(&album, &start, &can_start)));
        let (opening, app_of, soon) = (Rc::clone(&list), Rc::clone(app), Rc::clone(&first));
        let open = move || {
            // Whoever presses Enter does not wait until it is chosen.
            if let Some(key) = soon.take() {
                take(&app_of, key);
            }
            if !opening.open() {
                opening.enter();
            }
        };
        let going = Rc::clone(&list);
        seek.when_done(open, move || going.enter());
        pane.set_content(&list.widget);
        let choosing = Rc::clone(app);
        list.when_chosen(move |row| {
            // What is not in the list any more stays chosen, because a search hides it only for a moment.
            if let Some(Row::Program(item)) = row {
                take(&choosing, item.key.clone());
            }
        });
        Self {
            pane,
            aside,
            list,
            app: Rc::clone(app),
            known: Rc::clone(known),
            seek,
            is_typed,
            first,
            chips,
            filters,
            count,
            shown: RefCell::default(),
            reason: RefCell::default(),
        }
    }

    pub fn update(&self) {
        let (sought, wanted) = {
            let choice = &self.app.choices.borrow().programs;
            (choice.sought.clone(), choice.filter)
        };
        self.known.seek(&sought);
        self.seek.set(&sought);
        let count = self.known.now().count;
        if count > 0 {
            self.seek.name(&format!("Search {} packages", words::thousands(count)));
        }
        let is_search = !sought.trim().is_empty();
        let (all, found) = self.items(is_search);
        let is_here = |filter: Filter| all.iter().any(|item| filter.takes(item));
        let filter = if is_here(wanted) { wanted } else { Filter::All };
        self.show_filters(&all, filter, is_search);
        set_text(&self.count, &found.as_ref().map(|(_, count)| in_words(*count)).unwrap_or_default());
        self.count.set_visible(is_search);

        let reason = self.reason(is_search, all.is_empty(), found.as_ref().map(|(items, _)| items.len()));
        let items = match found {
            Some((items, _)) => Some(items),
            // While the first answer is on its way, the list stays as it is.
            None if is_search => None,
            None => {
                let items: Vec<Item> = all.into_iter().filter(|item| filter.takes(item)).collect();
                self.choose_first(&items, filter);
                Some(items)
            }
        };
        // While somebody still waits for an answer, it is the old list.
        if let Some(items) = items {
            // Whoever types is ahead of what was found.
            let answered = self.known.now().found.as_ref().map(|(words, _)| words.clone());
            let answered = answered.unwrap_or_default();
            if is_search && answered == sought && self.is_typed.take() {
                self.choose_soon(answered.clone(), items.first().map(|item| item.key.clone()));
            }
            let shown = (answered, filter);
            let is_other = self.shown.replace(shown.clone()) != shown;
            if is_other {
                self.list.start();
            }
            self.list.set(programs::rows(items));
            if is_other && !is_search {
                self.list.reveal();
            }
        }
        self.say(reason);
        let chosen = self.app.choices.borrow().programs.chosen.as_ref().map(Key::text);
        self.list.choose(chosen.as_deref());
    }

    /// Everything that somebody has, and what was found with the number of all results.
    fn items(&self, is_search: bool) -> (Vec<Item>, Option<(Vec<Item>, usize)>) {
        let (data, choices, slow) =
            (self.app.data.borrow(), self.app.choices.borrow(), self.app.slow.borrow());
        let known = self.known.now();
        let sources = Sources {
            lists: data.home.lists(),
            wanted: choices.draft.now(),
            mine: &data.programs,
            news: &data.program_news,
            known: &known.known,
            installed: slow.installed.as_deref(),
            pictures: known.pictures.as_deref(),
        };
        let found = known.found.as_ref().filter(|_| is_search);
        (sources.chosen(), found.map(|(_, found)| (sources.found(found, RESULTS), found.len())))
    }

    fn reason(&self, is_search: bool, has_nobody: bool, found: Option<usize>) -> Option<Reason> {
        let known = self.known.now();
        match found {
            _ if !self.app.data.borrow().is_loaded => Some(Reason::Waiting("Reading your system")),
            None if !is_search => has_nobody.then_some(Reason::Nobody),
            None => match &known.problem {
                Some(problem) => Some(Reason::Broken(problem.clone())),
                None => self
                    .known
                    .is_fetching()
                    .then_some(Reason::Waiting("Getting the list of all packages. That takes a minute")),
            },
            Some(0) => {
                let words = known.found.as_ref().map(|(words, _)| words.trim().to_string());
                Some(Reason::NotFound(words.unwrap_or_default()))
            }
            Some(_) => None,
        }
    }

    /// Chooses the best of what was found, if nobody types or clicks for a moment.
    fn choose_soon(&self, sought: String, first: Option<Key>) {
        let (app, before) = (Rc::clone(&self.app), self.app.choices.borrow().programs.chosen.clone());
        self.first.replace(first.filter(|first| before.as_ref() != Some(first)));
        let soon = Rc::clone(&self.first);
        glib::timeout_add_local_once(PAUSE, move || {
            let is_same = {
                let choice = &app.choices.borrow().programs;
                choice.sought == sought && choice.chosen == before
            };
            if is_same && let Some(first) = soon.take() {
                take(&app, first);
            }
        });
    }

    /// There is always something to look at, and it belongs to what is listed when somebody chooses another filter.
    fn choose_first(&self, items: &[Item], filter: Filter) {
        let has_lists = self.app.data.borrow().home.lists().is_some();
        let choice = &mut self.app.choices.borrow_mut().programs;
        let is_other = self.shown.borrow().1 != filter && filter != Filter::All;
        let is_there = items.iter().any(|item| Some(&item.key) == choice.chosen.as_ref());
        if choice.chosen.is_none() && has_lists || is_other && !is_there {
            choice.chosen = items.first().map(|item| item.key.clone());
        }
    }

    fn show_filters(&self, items: &[Item], chosen: Filter, is_search: bool) {
        for (filter, chip) in &self.filters {
            let count = items.iter().filter(|item| filter.takes(item)).count();
            chip.set_visible(count > 0);
            let text = format!("{} {count}", filter.name());
            if chip.label().as_deref() != Some(&text) {
                chip.set_label(&text);
            }
            chip.set_active(*filter == chosen);
        }
        self.chips.set_visible(!items.is_empty() && !is_search);
        // Without anything in it, the line of the frame has no gap.
        self.aside.set_visible(!items.is_empty() || is_search);
    }

    /// Says in the middle of the pane why there is no list.
    fn say(&self, reason: Option<Reason>) {
        if *self.reason.borrow() == reason {
            return;
        }
        let words = reason.as_ref().map(|reason| self.words(reason));
        self.pane.say(words.as_ref());
        self.reason.replace(reason);
    }

    fn words(&self, reason: &Reason) -> gtk::Widget {
        match reason {
            Reason::Waiting(text) => {
                let row = line(10.0);
                row.set_halign(gtk::Align::Center);
                row.append(&spinner());
                row.append(&label(text, &["dim"]));
                row.upcast()
            }
            Reason::Nobody => {
                empty("box", "No programs yet", "Search for one above. What you add is listed here.").upcast()
            }
            Reason::NotFound(words) => {
                let text = format!("No package has “{words}” in its name or description.");
                empty("search", "Nothing found", &text).upcast()
            }
            Reason::Broken(problem) => {
                let whole = column(12.0);
                whole.append(&empty("alert", &problem.title, &problem.text()));
                let known = Rc::clone(&self.known);
                let again = button("refresh", "Try again", &[], move || known.fetch());
                again.set_halign(gtk::Align::Center);
                whole.append(&again);
                whole.upcast()
            }
        }
    }
}

fn in_words(count: usize) -> String {
    if count > RESULTS {
        return format!("{RESULTS} of {} found", words::thousands(count));
    }
    format!("{count} found")
}
