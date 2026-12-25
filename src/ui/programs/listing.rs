//! The left side of the page: the search, the filters, and the list with what somebody has or with what was found.

use std::{cell::RefCell, rc::Rc};

use gtk::prelude::*;

use super::{
    super::{
        App,
        list::List,
        pane::Pane,
        seek::Seek,
        widgets::{Wrap, button, column, empty, label, line, set_text, spinner},
        words,
    },
    choose,
    foot::Foot,
    item::{self, Filter, Item, Key, Sources},
    known::Knowledge,
    rows::{Line, Turn},
};
use crate::engine::explain::Problem;

/// How many results are listed. A better word helps more than a longer list.
const RESULTS: usize = 500;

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
    pub list: Rc<List<Line>>,
    app: Rc<App>,
    known: Rc<Knowledge>,
    seek: Seek,
    chips: Wrap,
    filters: [(Filter, gtk::ToggleButton); 4],
    count: gtk::Label,
    /// What the list was made for last.
    shown: RefCell<(String, Filter)>,
    reason: RefCell<Option<Reason>>,
}

impl Listing {
    pub fn new(app: &Rc<App>, known: &Rc<Knowledge>, foot: &Rc<Foot>) -> Self {
        let pane = Pane::new("Programs");
        let (aside, chips, count) = (line(0.0), Wrap::new(2.0), label("", &["dim"]));
        chips.add_css_class("filters");
        let filters = Filter::ALL.map(|filter| {
            let chip = gtk::ToggleButton::builder().tooltip_text(filter.hint()).css_classes(["all"]).build();
            let app = Rc::clone(app);
            chip.connect_clicked(move |_| choose(&app, |choice| choice.filter = filter));
            chips.append(&chip);
            (filter, chip)
        });
        aside.append(&chips);
        aside.append(&count);
        pane.set_aside(&aside);
        let typing = Rc::clone(app);
        let seek = Seek::new("Search all packages", move |text| {
            choose(&typing, |choice| choice.sought = text.into());
        });
        pane.add_row(&seek.widget);
        let turning = Rc::clone(foot);
        let turn: Turn = Rc::new(move |key| turning.turn(key));
        let list = Rc::new(List::new(0.0, 1, move || Line::new(&turn)));
        let going = Rc::clone(&list);
        seek.when_done(move || going.enter());
        pane.set_content(&list.widget);
        let choosing = Rc::clone(app);
        list.when_chosen(move |item| {
            // What is not in the list any more stays chosen, because a search hides it only for a moment.
            if let Some(key) = item.map(|item| item.key.clone()) {
                choose(&choosing, |choice| (choice.chosen, choice.shows_start) = (Some(key), false));
            }
        });
        Self {
            pane,
            list,
            app: Rc::clone(app),
            known: Rc::clone(known),
            seek,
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
                let mut items: Vec<Item> = all.into_iter().filter(|item| filter.takes(item)).collect();
                item::group(&mut items);
                self.choose_first(&items);
                Some(items)
            }
        };
        // While somebody still waits for an answer, it is the old list.
        if let Some(items) = items {
            self.list.set(items);
            // Whoever types is ahead of what was found.
            let answered = self.known.now().found.as_ref().map(|(words, _)| words.clone());
            let shown = (answered.unwrap_or_default(), filter);
            if self.shown.replace(shown.clone()) != shown {
                self.list.start();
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

    /// There is always something to look at.
    fn choose_first(&self, items: &[Item]) {
        let has_lists = self.app.data.borrow().home.lists().is_some();
        let choice = &mut self.app.choices.borrow_mut().programs;
        if choice.chosen.is_none() && has_lists {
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
