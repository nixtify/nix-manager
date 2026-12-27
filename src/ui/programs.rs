//! The programs that somebody has chosen, and every other one that there is. What is changed here goes into the lists of
//! the configuration, and is built once for all of it.

mod acts;
mod album;
mod face;
mod facts;
mod file;
mod fold;
mod gallery;
mod known;
mod listing;
mod picture;
mod pixels;
mod places;
mod rows;
mod selected;
mod top;

use std::{
    collections::{BTreeSet, HashSet},
    rc::Rc,
};

use gtk::{gdk, glib, prelude::*};

use super::{
    App,
    arrangement::Arrangement,
    bar::{Action, Bar},
    head::Head,
    mosaic::Plan,
    page::{Living, Page, What},
    pane::Pane,
    sheets,
    start::{self, Start},
    widgets::{Slot, column, label, line},
    words,
};
use crate::engine::{
    draft::Wish,
    history::Task,
    listfile::plain_name,
    lists::{Home, State},
    pictures,
};
use crate::view::{
    programs::{Filter, Key},
    subject::{self, Next, Standing, Subject},
};
use acts::Acts;
use album::Album;
use facts::{Asking, Facts, Question};
use file::File;
use known::Knowledge;
use listing::Listing;
use places::Places;
use selected::Selected;
use top::Top;

/// The programs, and the one that is chosen.
const PLANS: [Plan; 2] = [Plan { from: 760.0, map: &["PPPPDDD"] }, Plan { from: 0.0, map: &["=", "*"] }];
const LIST: char = 'p';
const DETAILS: char = 'd';
/// Room for the names in front of what somebody can open or choose in the details.
const NAMES: f32 = 92.0;

/// How to get a first list.
const START: start::Words = start::Words {
    title: "One file, then you add programs here",
    text: "The file lists your programs, and only those are shown here. Whatever else your configuration installs stays \
           where it is. You can always change the file by hand as well.",
    file: "An empty list",
    make: "Make the list",
    end: "The list is here as soon as both are there",
    shows_text: false,
};

/// What somebody has chosen on this page. It stays while the window is closed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choice {
    chosen: Option<Key>,
    sought: String,
    filter: Filter,
    shows_file: bool,
    /// How to get lists, in place of the chosen program.
    shows_start: bool,
    /// Where the next program goes.
    next: Next,
    /// Which screenshot of the chosen program. It goes on after the last one.
    picture: isize,
    /// What is open in the details, by its name. It stays so for the next program.
    opened: BTreeSet<&'static str>,
}

impl Choice {
    /// Shows this program beside the list.
    fn take(&mut self, key: Key) {
        if self.chosen.as_ref() != Some(&key) {
            self.picture = 0;
        }
        (self.chosen, self.shows_start) = (Some(key), false);
    }
}

pub struct Programs {
    app: Rc<App>,
    panes: Arrangement,
    head: Head,
    listing: Listing,
    side: Pane,
    file_button: gtk::ToggleButton,
    top: Top,
    selected: Selected,
    file: Rc<File>,
    start: Start,
    acts: Rc<Acts>,
    album: Rc<Album>,
    /// What stands in the middle of the details while there is nothing else.
    hint: Slot<&'static str>,
    known: Rc<Knowledge>,
    asking: Rc<Asking>,
}

impl Programs {
    pub fn new(app: &Rc<App>) -> Rc<Self> {
        let (known, asking) = (Knowledge::new(app), Asking::new(app));
        let checking = Rc::clone(app);
        let hint = "Look for updates (Ctrl+R)";
        let head = Head::new().action("refresh", "Check", hint, move || checking.check());
        let (album, places) = (Rc::<Album>::default(), Places::new(app));
        let acts = Acts::new(app, &known, &places);
        let listing = Listing::new(app, &known, &album, &acts);

        let side = Pane::new("Details");
        let file_button = gtk::ToggleButton::builder()
            .label("File")
            .tooltip_text("Shows what is written into your configuration")
            .css_classes(["all"])
            .build();
        let showing = Rc::clone(app);
        file_button.connect_clicked(move |button| {
            let shows_file = button.is_active();
            choose(&showing, |choice| choice.shows_file = shows_file);
        });
        let aside = line(0.0);
        aside.add_css_class("filters");
        aside.append(&file_button);
        side.set_aside(&aside);
        let again = Rc::clone(&asking);
        let top = Top::new(&album, &acts);
        let selected = Selected::new(app, &album, &places, move || again.retry());
        let (file, start, hint) = (File::new(app), Start::new(app, START), Slot::new());
        let content = column(0.0);
        for part in [&selected.widget, &start.widget, &hint.place] {
            content.append(part);
        }
        content.append(&file.widget);
        side.add_row(&top.widget);
        side.set_content(&content);

        let panes = Arrangement::new(app, Page::Programs, &PLANS);
        panes.set_head(&head.widget);
        panes.put(LIST, "Programs", &listing.pane);
        panes.put(DETAILS, "Details", &side);
        let page = Rc::new(Self {
            app: Rc::clone(app),
            panes,
            head,
            listing,
            side,
            file_button,
            top,
            selected,
            file,
            start,
            acts,
            album,
            hint,
            known,
            asking,
        });
        page.listen();
        page
    }

    /// Lets the list lead to the details.
    fn listen(self: &Rc<Self>) {
        let own = Rc::downgrade(self);
        self.listing.list.when_opened(move |_| {
            if let Some(own) = own.upgrade() {
                own.panes.open(DETAILS);
                own.acts.focus();
            }
        });
        // Without room for both, a click leads there as well. The keyboard only does that with Enter.
        let click = gtk::GestureClick::new();
        let own = Rc::downgrade(self);
        click.connect_released(move |click, _, x, y| {
            let shelf = click.widget();
            let below = shelf.and_then(|shelf| shelf.pick(x, y, gtk::PickFlags::DEFAULT));
            if !std::iter::successors(below, |part| part.parent()).any(|part| rows::is_program(&part)) {
                return;
            }
            // The list has not chosen the row yet, and could not without being seen.
            let own = own.clone();
            glib::idle_add_local_once(move || {
                if let Some(own) = own.upgrade().filter(|own| own.panes.is_folded()) {
                    own.panes.open(DETAILS);
                }
            });
        });
        self.listing.list.widget.add_controller(click);
    }

    /// Everything that somebody has, wants or looks at, by its name in a list.
    fn names(&self) -> HashSet<String> {
        let (data, choices) = (self.app.data.borrow(), self.app.choices.borrow());
        let listed = data.home.lists().into_iter().flat_map(|lists| {
            lists.programs.iter().map(|program| &program.name).chain(&lists.leaving).cloned()
        });
        let mine = data.programs.iter().filter_map(|entry| plain_name(entry.short()));
        let chosen = match &choices.programs.chosen {
            Some(Key::Package(name)) => Some(name.clone()),
            _ => None,
        };
        let wanted = choices.draft.now().programs.keys().cloned();
        listed.chain(mine).chain(wanted).chain(chosen).collect()
    }

    fn show_head(&self) {
        let data = self.app.data.borrow();
        let checked = match data.check.time {
            0 => "not checked yet".to_string(),
            time => format!("checked {}", words::ago(time)),
        };
        let channel = self.app.channel();
        let known = self.known.now();
        let pictures = match (&known.no_pictures, &known.pictures) {
            (Some(problem), _) => format!(". {}", problem.title),
            (None, Some(pictures)) if pictures.channel != pictures::home(&channel) => {
                format!(". Pictures are those of {}", pictures.channel)
            }
            _ => String::new(),
        };
        self.head.show("Programs", &format!("{channel}, {checked}{pictures}"));
        self.head.set_busy(self.app.busy.checking.get());
    }

    fn show_side(&self, is_new: bool) {
        let choice = self.app.choices.borrow().programs.clone();
        let (home, is_loaded) = {
            let data = self.app.data.borrow();
            (data.home.clone(), data.is_loaded)
        };
        let subject = choice.chosen.as_ref().map(|key| subject(&self.app, key, &self.known));
        let has_lists = home.lists().is_some();
        // Without a list, how to get one is what matters until somebody looks at a program.
        let shows_start = is_loaded && !has_lists && (choice.shows_start || subject.is_none());
        let subject = subject.filter(|_| !shows_start);
        let shows_file = choice.shows_file && has_lists && subject.is_some();
        // The line of the frame goes on where there is no button.
        if let Some(place) = self.file_button.parent() {
            place.set_visible(has_lists);
        }
        self.file_button.set_sensitive(subject.is_some());
        self.file_button.set_active(shows_file);
        self.start.widget.set_visible(shows_start);
        self.file.widget.set_visible(shows_file);
        self.selected.widget.set_visible(subject.is_some() && !shows_file);
        self.top.widget.set_visible(subject.is_some());
        if let Home::NoList(proposal) = &home
            && shows_start
        {
            self.start.show(proposal);
        }
        self.hint.place.set_visible(subject.is_none() && !shows_start);
        self.hint.show("Choose a program to see more about it", |place, text| {
            place.append(&label(text, &["dim"]));
        });
        let channel = self.app.channel();
        let facts = self.asking.about(subject.as_ref().map(|subject| Question::about(subject, &channel)));
        match subject {
            Some(subject) => self.show_subject(&subject, &facts, shows_file, is_new),
            None => self.side.set_title("Details"),
        }
    }

    fn show_subject(&self, subject: &Subject, facts: &Facts, shows_file: bool, is_new: bool) {
        self.top.show(subject, facts, self.known.now().pictures.is_some());
        self.acts.show(subject, facts);
        if !shows_file {
            self.side.set_title("Details");
            self.selected.show(subject, facts);
            return;
        }
        let (data, choices) = (self.app.data.borrow(), self.app.choices.borrow());
        let Some(lists) = data.home.lists() else { return };
        let list = match &subject.standing {
            Standing::Listed { line, .. } | Standing::Leaving(line) => line.list.clone(),
            _ => lists.files.last().map(|list| list.name.clone()).unwrap_or_default(),
        };
        self.side.set_title(&list);
        self.file.show(&list, choices.draft.now().changes(lists), &subject.name, is_new);
    }
}

/// Everything that is known about a program at once.
fn subject(app: &App, key: &Key, known: &Knowledge) -> Subject {
    let (data, choices, slow) = (app.data.borrow(), app.choices.borrow(), app.slow.borrow());
    let has_index = known.now().index.is_some();
    let installed = slow.installed.as_deref();
    let from = subject::Known { data: &data, wanted: choices.draft.now(), installed, has_index };
    let subject = Subject::new(&from, key, |name| known.about(name));
    let look = subject.found.as_ref().and_then(|found| known.now().look(found).cloned());
    Subject { look, ..subject }
}

impl App {
    /// Remembers how a program has to stand in a list until it is built. Without a line, it goes.
    fn wish(self: &Rc<Self>, name: &str, wish: Wish) {
        self.want(|wanted| wanted.wish(name, wish));
    }
}

fn choose(app: &Rc<App>, change: impl FnOnce(&mut Choice)) {
    change(&mut app.choices.borrow_mut().programs);
    app.changed_on(&[Page::Programs], What::CHOICE);
}

impl Living for Programs {
    fn widget(&self) -> gtk::Widget {
        self.panes.widget()
    }

    fn update(&self, what: What) {
        if what == What::LOOK {
            return;
        }
        if what.has(What::DATA) {
            self.asking.look_again();
            self.known.try_again();
            self.album.try_again();
        }
        if what.has(What::DATA | What::CHOICE) {
            self.known.refresh(self.names());
        }
        self.show_head();
        self.listing.update();
        self.show_side(what.has(What::DATA));
    }

    fn bar(&self) -> Bar {
        let app = &self.app;
        let data = app.data.borrow();
        let mut files = data.home.lists().into_iter().flat_map(|lists| &lists.files);
        if let Some(problem) = files.find_map(|list| list.problem.as_ref()) {
            // Nothing can be written before that is right again.
            let opening = Rc::clone(app);
            let open = Action::new("folder", "Open", move || opening.open_configuration());
            let hint = "Opens the folder of your configuration (Ctrl+O)";
            return Bar::new(&problem.title, problem.text()).action(open.hint(hint));
        }
        if let Some(bar) = app.draft_bar(Page::Programs) {
            return bar;
        }
        let names: Vec<String> = data.program_news.keys().cloned().collect();
        if !names.is_empty() {
            let (title, detail) = (words::count(names.len(), "update"), names.join(", "));
            let updating = Rc::clone(app);
            let update = Action::new("download", "Update all", move || {
                updating.order(Task::UpdatePrograms { names: names.clone() })
            });
            return Bar::new(title, detail).action(update.best().ready(!app.is_working()));
        }
        let (title, detail) = if let Home::Lists(lists) = &data.home {
            let is_here = |state: State| state != State::NotBuilt;
            let built = lists.programs.iter().filter(|one| one.line.is_on && is_here(one.state)).count();
            let files: Vec<&str> = lists.files.iter().map(|list| list.name.as_str()).collect();
            (format!("{} in your system", words::count(built, "program")), files.join(", "))
        } else if data.is_loaded {
            let title = format!("{} of your own", words::count(data.programs.len(), "program"));
            (title, "Your configuration has no list of programs yet".into())
        } else {
            return Bar::default();
        };
        let Some(last) = data.last_change.clone() else { return Bar::new(title, detail) };
        let what = if last.what.is_empty() { "Changed".into() } else { last.what.join(", ") };
        let detail = format!("Yours: {what}, {}", words::ago(last.time));
        let going = Rc::clone(app);
        let undo = Action::new("restore", "Undo", move || {
            let (app, before) = (Rc::clone(&going), last.before);
            let text = format!("{what}. Your own programs are then as they were before that.");
            sheets::ask(&going, "Take the last change back?", &text, "Undo", move || {
                app.order(Task::RestorePrograms { number: before });
            });
        });
        let undo = undo.quiet().hint("Takes the last change of your own programs back");
        Bar::new(title, detail).action(undo.ready(!app.is_working()))
    }

    fn shown(&self, is_shown: bool) {
        if !is_shown {
            self.asking.stop();
        } else if self.app.data.borrow().is_loaded {
            // Somebody may have changed a list in the meantime.
            self.app.load(false);
        }
    }

    fn press(&self, key: gdk::Key) -> bool {
        self.selected.gallery.press(key)
    }

    fn back(&self) -> bool {
        let shows_file = self.app.choices.borrow().programs.shows_file;
        if shows_file {
            choose(&self.app, |choice| choice.shows_file = false);
        }
        let is_back = !shows_file && self.acts.leave();
        let was_folded = !shows_file && self.panes.is_folded() && self.panes.open(LIST);
        if is_back {
            self.listing.list.widget.grab_focus();
        }
        shows_file || is_back || was_folded
    }
}

impl App {
    /// The list of packages that the system comes from.
    pub(super) fn channel(&self) -> String {
        self.data.borrow().channel(self.settings.borrow().programs.address().as_deref())
    }

    /// Goes to the page and puts the cursor into the search.
    pub(super) fn search_programs(self: &Rc<Self>) {
        self.go(Page::Programs);
        self.seek();
    }
}
