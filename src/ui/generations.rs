//! The versions of the system on a line: what they are, what they changed, and which of them stay.

mod compare;
mod facts;
mod moment;
mod place;

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use gtk::{Align, pango::EllipsizeMode, prelude::*};

use super::{
    App,
    arrangement::Arrangement,
    bar::{Action, Bar},
    head::Head,
    mosaic::Plan,
    page::{Living, Page, What},
    pane::Pane,
    sheets,
    widgets::{column, empty, icon_button, label, leave, line, set_class, set_text, waiting},
    words,
};
use crate::engine::{
    generations::{Generation, older_than},
    history::Task,
};
pub use compare::{Difference, compare};
use facts::{Form, Known};
use moment::Moment;
use place::Place;

/// The history has the page for itself.
const PLANS: [Plan; 1] = [Plan { from: 0.0, map: &["H"] }];

pub struct Generations {
    app: Rc<App>,
    panes: Arrangement,
    head: Head,
    pane: Pane,
    history: gtk::Box,
    place: Place,
    moments: RefCell<BTreeMap<u32, Moment>>,
    /// The one that is open right now.
    opened: Cell<Option<u32>>,
    /// Whether the pane says that there are none, and whether that is certain.
    missing: Cell<Option<bool>>,
    keeping: Keeping,
}

impl Generations {
    pub fn new(app: &Rc<App>) -> Self {
        let (panes, head) = (Arrangement::new(app, Page::Generations, &PLANS), Head::new());
        let (pane, history) = (Pane::new("History"), column(0.0));
        pane.set_content(&history);
        panes.set_head(&head.widget);
        panes.put('h', "History", &pane);
        Self {
            app: Rc::clone(app),
            panes,
            head,
            pane,
            place: Place::new(&history),
            history,
            moments: RefCell::default(),
            opened: Cell::default(),
            missing: Cell::default(),
            keeping: Keeping::new(app),
        }
    }

    fn show_head(&self, count: usize) {
        let note = match Form::now() {
            _ if count == 0 => return self.head.show("Generations", ""),
            Form::Wide => "Every build is kept as a generation, and you can go back to each of them",
            _ => "You can go back to each of them",
        };
        self.head.show(&words::count(count, "generation"), note);
    }

    /// Says why there is nothing on the line.
    fn show_missing(&self, missing: Option<bool>) {
        // The frame ends below the last row, or at the bar if there are more.
        self.pane.set_valign(if missing.is_some() { Align::Fill } else { Align::Start });
        if self.missing.replace(missing) == missing {
            return;
        }
        let words = missing.map(|is_certain| match is_certain {
            true => empty("layers", "There are none", "This does not seem to be NixOS."),
            false => waiting("Reading your system"),
        });
        self.pane.say(words.as_ref().map(Cast::upcast_ref));
    }

    /// Brings all rows in line. What somebody looks at stays where it is, above all a row that was just clicked.
    fn show_history(&self, known: &Known, form: Form) {
        let mut moments = self.moments.borrow_mut();
        let is_there = |number: u32| known.list.iter().any(|one| one.number == number);
        let opened = self.app.choices.borrow().opened.filter(|number| is_there(*number));
        let before = self.opened.replace(opened);
        let clicked = if opened == before { None } else { opened.or(before) };
        let clicked = clicked.and_then(|number| self.place.hold(number, moments.get(&number)?));
        let held = clicked.or_else(|| self.place.hold_first(moments.iter()));

        moments.retain(|number, moment| {
            let is_there = is_there(*number);
            if !is_there {
                leave(&moment.whole);
            }
            is_there
        });
        for one in known.list {
            moments.entry(one.number).or_insert_with(|| Moment::new(&self.app, one.number));
        }
        let rows: Vec<(u32, &Moment)> =
            known.list.iter().filter_map(|one| Some((one.number, moments.get(&one.number)?))).collect();
        // A row that closes above the clicked one has to be gone at once.
        let glides = !before.zip(opened).is_some_and(|(before, opened)| before > opened);
        for (at, (number, row)) in rows.iter().enumerate() {
            row.put(&self.history, at.checked_sub(1).map(|above| rows[above].1));
            row.update(known, at, form);
            if Some(*number) == opened {
                row.open(&self.app, known, at, form, glides);
            } else {
                row.close(glides);
            }
        }
        if let Some(held) = held {
            self.place.restore(&held, rows.iter().copied());
        }
        if let Some(row) = opened.filter(|_| opened != before).and_then(|number| moments.get(&number)) {
            self.place.follow(row);
        }
    }

    /// The ways back to the generation that is open. The running one, which also comes with the next start, has none.
    fn way_back(&self) -> Option<Bar> {
        let (data, opened) = (self.app.data.borrow(), self.app.choices.borrow().opened?);
        let one = data.generations.iter().find(|one| one.number == opened)?;
        let go = |symbol, text, now: bool| {
            let (asking, number) = (Rc::clone(&self.app), one.number);
            let action = Action::new(symbol, text, move || {
                let going = Rc::clone(&asking);
                let title = format!("Go to generation {number}?");
                let text =
                    "Your files stay as they are. The next build starts from your configuration again.";
                let action = if now { "Switch" } else { "Use after restart" };
                sheets::ask(&asking, &title, text, action, move || going.order(Task::GoTo { number, now }));
            });
            action.ready(!self.app.is_working())
        };
        let bar = Bar::new(format!("Generation {opened}"), format!("Built {}", words::ago(one.created)));
        let later = || go("power", "Use after restart", false).short("After restart");
        let now = || go("restore", "Switch to this", true).short("Switch");
        match (one.is_running, one.is_next) {
            (true, true) => None,
            (true, false) => Some(bar.action(later().best())),
            (false, true) => Some(bar.action(now().best())),
            (false, false) => Some(bar.action(later()).action(now().best())),
        }
    }

    /// What would go, how much that frees, and the button that does it.
    fn removing(&self, leaving: &BTreeSet<u32>, is_marked: bool) -> Bar {
        let (app, keep, count) = (&self.app, self.keep(), leaving.len());
        let form = Form::now();
        let title = match form {
            _ if is_marked => format!("{count} marked"),
            Form::Wide | Form::Middle if count == 0 => "Nothing to remove".into(),
            Form::Wide => format!("{} can go", words::count(count, "older generation")),
            Form::Middle | Form::Narrow => format!("{count} can go"),
        };
        let detail = match &app.slow.borrow().store {
            _ if count == 0 && form == Form::Narrow => String::new(),
            _ if count == 0 => format!("The newest {keep} stay, and so does what is in use"),
            Some(store) => match store.freed(&|number| leaving.contains(&number)) {
                ..1_000_000 if form == Form::Narrow => "Frees little".into(),
                ..1_000_000 => "Frees almost nothing".into(),
                size => format!("Frees {}", words::size(size)),
            },
            None if app.busy.weighing.get() => "Weighing them".into(),
            None => app.busy.unreadable.borrow().as_ref().map_or_else(String::new, |why| why.title.clone()),
        };
        let bar = Bar::new(title, detail);
        let bar = if is_marked {
            let clearing = Rc::clone(app);
            bar.action(Action::new("", "Clear", move || clear_marks(&clearing)).quiet())
        } else {
            bar.with(&self.keeping.widget)
        };
        let (asking, numbers) = (Rc::clone(app), leaving.iter().copied().collect::<Vec<u32>>());
        let text = if is_marked { format!("Remove {count}") } else { "Remove older".into() };
        let remove = Action::new("delete", text, move || {
            let (deleting, numbers) = (Rc::clone(&asking), numbers.clone());
            let title = format!("Remove {}?", words::count(count, "generation"));
            let text = "There is no way back to what is removed. The running system and the next start stay.";
            sheets::confirm(&asking, &title, text, "Remove", move || {
                deleting.order(Task::Delete { numbers: numbers.clone() })
            });
        })
        .short("Remove")
        .ready(count > 0 && !app.is_working());
        bar.action(if count > 0 { remove.best() } else { remove })
    }

    fn keep(&self) -> u32 {
        self.app.settings.borrow().generations.keep
    }

    /// Those that would go, and whether somebody has marked them. Otherwise it is everything that is too old.
    fn leaving(&self, list: &[Generation]) -> (BTreeSet<u32>, bool) {
        let marked = self.app.choices.borrow().marked.clone();
        if marked.is_empty() { (older_than(list, self.keep() as usize), false) } else { (marked, true) }
    }
}

impl Living for Generations {
    fn widget(&self) -> gtk::Widget {
        self.panes.widget()
    }

    fn update(&self, _: What) {
        let app = &self.app;
        app.weigh();
        compare(app);
        let (data, differences) = (app.data.borrow(), app.differences.borrow());
        let list = &data.generations;
        self.show_head(list.len());
        self.show_missing(list.is_empty().then_some(data.is_loaded));
        let (leaving, is_marked) = self.leaving(list);
        let marked = if is_marked { leaving.clone() } else { BTreeSet::new() };
        set_class(&self.history, "marking", is_marked);
        self.keeping.show(self.keep());
        let known = Known {
            list,
            keep: self.keep() as usize,
            marked: &marked,
            leaving: &leaving,
            differences: &differences,
            most: facts::most(&differences),
            usage: &data.usage,
        };
        self.show_history(&known, Form::now());
    }

    /// What is marked goes before what is open, because somebody also looks at a generation before it is removed.
    fn bar(&self) -> Bar {
        let data = self.app.data.borrow();
        if data.generations.is_empty() {
            return Bar::default();
        }
        let (leaving, is_marked) = self.leaving(&data.generations);
        let way_back = if is_marked { None } else { self.way_back() };
        way_back.unwrap_or_else(|| self.removing(&leaving, is_marked))
    }

    fn back(&self) -> bool {
        if self.app.stop_seeking() {
            return true;
        }
        let (is_open, is_marked) = {
            let mut choices = self.app.choices.borrow_mut();
            (choices.opened.take().is_some(), !choices.marked.is_empty())
        };
        if is_open {
            self.app.changed_on(&[Page::Generations], What::CHOICE);
        } else if is_marked {
            clear_marks(&self.app);
        }
        is_open || is_marked
    }
}

fn clear_marks(app: &Rc<App>) {
    app.choices.borrow_mut().marked.clear();
    app.changed_on(&[Page::Generations], What::CHOICE);
}

/// How many of the newest ones stay.
struct Keeping {
    widget: gtk::Box,
    less: gtk::Button,
    number: gtk::Label,
}

impl Keeping {
    fn new(app: &Rc<App>) -> Self {
        let widget = line(2.0);
        widget.set_valign(Align::Center);
        let keeping = label("Keep", &["dim"]);
        keeping.set_ellipsize(EllipsizeMode::None);
        let step = |symbol, hint, step: i32| {
            let app = Rc::clone(app);
            icon_button(symbol, hint, move || {
                app.change(|settings| {
                    let keep = settings.generations.keep.saturating_add_signed(step);
                    settings.generations.keep = keep.clamp(1, 99);
                });
                app.changed_on(&[Page::Generations], What::CHOICE);
            })
        };
        let (less, more) = (step("minus", "Keep fewer", -1), step("plus", "Keep more", 1));
        let number = label("", &["figure"]);
        number.set_width_chars(2);
        number.set_xalign(0.5);
        widget.append(&keeping);
        widget.append(&less);
        widget.append(&number);
        widget.append(&more);
        Self { widget, less, number }
    }

    fn show(&self, keep: u32) {
        self.less.set_sensitive(keep > 1);
        if set_text(&self.number, &keep.to_string()) {
            self.number.set_tooltip_text(Some(&format!("The newest {keep} stay")));
        }
    }
}
