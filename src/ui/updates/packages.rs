//! The packages that an update changes, with filters and a search. Without an update, those that came last.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
};

use gtk::{Align, pango::EllipsizeMode, prelude::*};

use super::{
    super::{
        App,
        generations::{self, Difference},
        list::{List, Row},
        outlook::Outlook,
        page::{Page, What},
        pane::Pane,
        seek::Seek,
        versions::{self, Columns, Entry, Line},
        widgets::{Wrap, column, empty, paragraph, spinner, waiting},
    },
    Act, last_time,
};
use crate::engine::{
    explain::Problem,
    store::{Change, Kind},
};

/// How wide a row has to be at 100%, before there are two of them side by side.
const WIDTH: f32 = 340.0;

/// Lines of what Nix said about an update that would not work.
const EXCERPT: i32 = 8;

/// What somebody looks for among the packages. It stays while the window is closed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    filter: Filter,
    sought: String,
    /// Packages whose versions are shown.
    open: BTreeSet<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    /// The first number of the version is another one, so more than usual can be different.
    Large,
    Built,
    New,
    Gone,
}

impl Filter {
    const ALL: [Self; 5] = [Self::All, Self::Large, Self::Built, Self::New, Self::Gone];

    fn name(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Large => "Big jumps",
            Self::Built => "Built here",
            Self::New => "New",
            Self::Gone => "Gone",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::All => "Every package that changes",
            Self::Large => "The first number of the version is another one",
            Self::Built => "No server has these, so your computer builds them",
            Self::New => "Packages that were not there before",
            Self::Gone => "Packages that go away",
        }
    }

    fn takes(self, change: &Change, built_here: &BTreeSet<String>) -> bool {
        match self {
            Self::All => true,
            Self::Large => versions::pairs(change).iter().any(|(before, after)| {
                before.zip(*after).is_some_and(|(before, after)| first(before) != first(after))
            }),
            Self::Built => built_here.contains(&change.name),
            Self::New => change.kind == Kind::Added,
            Self::Gone => change.kind == Kind::Removed,
        }
    }
}

/// The part of a version before the first dot.
fn first(version: &str) -> &str {
    version.split(|letter: char| !letter.is_alphanumeric()).next().unwrap_or_default()
}

/// What there is to list.
#[derive(Clone, Debug, Default, PartialEq)]
struct Content {
    title: String,
    list: Vec<Change>,
    built_here: BTreeSet<String>,
}

impl Content {
    fn new(title: String, list: &[Change], built_here: &[String]) -> Self {
        // What is built again in the same version is no news for anybody.
        let list = list.iter().filter(|change| change.kind != Kind::Rebuilt).cloned().collect();
        Self { title, list, built_here: built_here.iter().cloned().collect() }
    }

    fn count(&self, filter: Filter) -> usize {
        self.list.iter().filter(|change| filter.takes(change, &self.built_here)).count()
    }

    fn found(&self, choice: &Choice) -> Vec<Entry> {
        // What was chosen for another list can have nothing in this one.
        let filter = if self.count(choice.filter) > 0 { choice.filter } else { Filter::All };
        let sought = choice.sought.trim().to_lowercase();
        let is_found = |change: &&Change| {
            filter.takes(change, &self.built_here) && change.name.to_lowercase().contains(&sought)
        };
        self.list.iter().filter(is_found).flat_map(|change| versions::unfold(change, &choice.open)).collect()
    }
}

/// Why there is no list.
#[derive(Clone, Debug, PartialEq)]
enum Reason {
    NothingChosen,
    Waiting(&'static str),
    /// The guess knows nothing, so Nix works it out. With the seconds that it needed the last time.
    Working(Option<u64>),
    /// The same, but only after the job that runs now.
    Later,
    /// Only Nix can say more, if somebody wants that. With the reason why nobody else can.
    Unknown(String),
    NothingChanges,
    /// The file with the sources cannot be read.
    NoSources(Problem),
    /// The chosen update would not work.
    Broken(Problem),
    /// Nothing to update, and nothing known about the last time.
    Quiet,
    NotFound(String),
}

pub struct Packages {
    pub pane: Pane,
    app: Rc<App>,
    chips: Wrap,
    filters: [(Filter, gtk::ToggleButton); 5],
    seek: Seek,
    list: List<Package>,
    columns: Rc<Cell<Columns>>,
    content: RefCell<Content>,
    choice: RefCell<Choice>,
    reason: RefCell<Option<Reason>>,
}

impl Packages {
    pub fn new(app: &Rc<App>) -> Self {
        let pane = Pane::new("Packages");
        let chips = Wrap::new(2.0);
        chips.add_css_class("filters");
        let filters = Filter::ALL.map(|filter| {
            let chip = gtk::ToggleButton::builder().tooltip_text(filter.hint()).css_classes(["all"]).build();
            let app = Rc::clone(app);
            chip.connect_clicked(move |_| {
                app.choices.borrow_mut().packages.filter = filter;
                app.changed_on(&[Page::Updates], What::CHOICE);
            });
            chips.append(&chip);
            (filter, chip)
        });
        pane.set_aside(&chips);
        let typing = Rc::clone(app);
        let seek = Seek::new("Find a package", move |text| {
            typing.choices.borrow_mut().packages.sought = text.into();
            typing.changed_on(&[Page::Updates], What::CHOICE);
        });
        pane.add_row(&seek.widget);
        let columns = Rc::new(Cell::default());
        let own = Rc::clone(&columns);
        let list = List::new(WIDTH, 2, move || Package(Line::new(&own)));
        let turning = Rc::clone(app);
        list.when_opened(move |entry: &Entry| {
            let Some(is_open) = entry.opens else { return };
            let mut choices = turning.choices.borrow_mut();
            let open = &mut choices.packages.open;
            if is_open {
                open.remove(&entry.key)
            } else {
                open.insert(entry.key.clone())
            };
            drop(choices);
            turning.changed_on(&[Page::Updates], What::CHOICE);
        });
        pane.set_content(&list.widget);
        Self {
            pane,
            app: Rc::clone(app),
            chips,
            filters,
            seek,
            list,
            columns,
            content: RefCell::default(),
            choice: RefCell::default(),
            reason: RefCell::default(),
        }
    }

    pub fn update(&self, app: &Rc<App>) {
        let choice = app.choices.borrow().packages.clone();
        let (content, reason) = match content(app) {
            Ok(content) => (content, None),
            Err(reason) => (Content { title: "Packages".into(), ..Content::default() }, Some(reason)),
        };
        self.pane.set_title(&content.title);
        self.seek.widget.set_visible(!content.list.is_empty());
        self.seek.set(&choice.sought);
        let is_new = *self.content.borrow() != content;
        if is_new {
            self.columns.set(versions::columns(&content.list, std::iter::empty()));
            for (filter, chip) in &self.filters {
                let count = content.count(*filter);
                chip.set_visible(count > 0);
                let text = format!("{} {count}", filter.name());
                if chip.label().as_deref() != Some(&text) {
                    chip.set_label(&text);
                }
            }
            self.chips.set_visible(!content.list.is_empty());
        }
        let is_here = |filter: Filter| content.count(filter) > 0;
        let chosen = if is_here(choice.filter) { choice.filter } else { Filter::All };
        for (filter, chip) in &self.filters {
            chip.set_active(*filter == chosen);
        }
        let before = self.choice.replace(choice.clone());
        let is_other = (before.filter, &before.sought) != (choice.filter, &choice.sought);
        if is_new || before != choice {
            let found = content.found(&choice);
            let is_empty = found.is_empty() && !content.list.is_empty();
            self.list.set(found);
            if is_other {
                self.list.start();
            }
            self.content.replace(content);
            self.say(reason.or_else(|| is_empty.then(|| Reason::NotFound(choice.sought.trim().into()))));
        } else if reason.is_some() {
            self.say(reason);
        }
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
        let quiet = |title: &str, text: &str| empty("box", title, text).upcast();
        match reason {
            Reason::NothingChosen => quiet("Nothing is chosen", "Tick a source to see what it changes."),
            Reason::NothingChanges => quiet(
                "No package gets a new version",
                "The update only changes settings, or packages are built again.",
            ),
            Reason::Quiet => {
                quiet("Nothing to update", "What an update changes stands here before you take it.")
            }
            Reason::NotFound(sought) => {
                quiet("Nothing found", &format!("No package here is called “{sought}”."))
            }
            Reason::NoSources(problem) => empty("alert", &problem.title, &problem.text()).upcast(),
            Reason::Broken(problem) => {
                let title = format!("This update would not work: {}", problem.title);
                let whole = empty("alert", &title, &problem.text());
                if !problem.excerpt.is_empty() {
                    let lines = paragraph(&problem.excerpt, &["excerpt"]);
                    lines.set_lines(EXCERPT);
                    lines.set_ellipsize(EllipsizeMode::End);
                    whole.append(&lines);
                }
                self.with_button(&whole, Act::Again)
            }
            Reason::Waiting(text) => waiting(text).upcast(),
            Reason::Later => quiet("Not known yet", "Nix works it out when the job is done."),
            Reason::Working(took) => {
                let whole = column(4.0);
                whole.append(&spinner());
                for text in ["Nix works out which packages change.", &last_time(*took)] {
                    let words = paragraph(text, &["dim"]);
                    words.set_xalign(0.5);
                    words.set_justify(gtk::Justification::Center);
                    whole.append(&words);
                }
                self.with_button(&whole, Act::Stop)
            }
            Reason::Unknown(why) => self.with_button(&empty("box", "Not worked out", why), Act::Look),
        }
    }

    fn with_button(&self, words: &gtk::Box, act: Act) -> gtk::Widget {
        let whole = column(12.0);
        whole.set_halign(Align::Center);
        let button = act.button(&self.app, &[]);
        button.set_halign(Align::Center);
        whole.append(words);
        whole.append(&button);
        whole.upcast()
    }
}

fn content(app: &Rc<App>) -> Result<Content, Reason> {
    let data = app.data.borrow();
    if !data.is_loaded {
        return Err(Reason::Waiting("Reading your system"));
    }
    if let Some(problem) = &data.lock_problem {
        return Err(Reason::NoSources(problem.clone()));
    }
    if data.news().is_empty() {
        return latest(app).ok_or(Reason::Quiet);
    }
    let outlook = app.outlook();
    match outlook {
        Outlook::NothingChosen => return Err(Reason::NothingChosen),
        Outlook::Failed(problem) => return Err(Reason::Broken(problem)),
        _ => {}
    }
    // The last list stays until there is a new one, so that it is not gone for a moment after every click.
    if let Some(preview) = &*app.preview.borrow()
        && !preview.changes.list.is_empty()
    {
        let built_here = preview.exact.as_ref().map(|exact| exact.built_here.as_slice());
        return Ok(Content::new("Packages".into(), &preview.changes.list, built_here.unwrap_or_default()));
    }
    Err(match outlook {
        Outlook::Guessing => Reason::Waiting("Finding out which packages change"),
        Outlook::Working => Reason::Working(data.exact_took),
        Outlook::Later => Reason::Later,
        Outlook::Exact => Reason::NothingChanges,
        _ => {
            let preview = app.preview.borrow();
            let why = preview.as_ref().and_then(|preview| preview.trouble.as_ref()).map(Problem::text);
            Reason::Unknown(why.unwrap_or_else(|| "Only Nix can tell which packages this changes.".into()))
        }
    })
}

/// Without news there is room for what came last.
fn latest(app: &Rc<App>) -> Option<Content> {
    generations::compare(app);
    let data = app.data.borrow();
    let running = data.running()?;
    match app.differences.borrow().get(&running.number) {
        Some(Difference::Known(changes)) if !changes.list.is_empty() => {
            let title = format!("What generation {} brought", running.number);
            Some(Content::new(title, &changes.list, &[]))
        }
        _ => None,
    }
}

/// The row of a package, or of one of its versions.
struct Package(Line);

impl Row for Package {
    type Of = Entry;

    fn key(entry: &Entry) -> &str {
        &entry.key
    }

    fn opens(entry: &Entry) -> Option<bool> {
        entry.opens
    }

    fn is_below(entry: &Entry) -> bool {
        entry.is_below
    }

    fn widget(&self) -> gtk::Widget {
        self.0.widget.clone().upcast()
    }

    fn show(&self, entry: &Entry) {
        self.0.show(entry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(name: &str, kind: Kind, before: &str, after: &str) -> Change {
        let (name, before, after) = (name.into(), before.into(), after.into());
        Change { name, kind, before, after, growth: 0, is_chosen: true }
    }

    fn content() -> Content {
        let list = [
            change("nettle", Kind::Updated, "3.10.2", "4.0"),
            change("mpv", Kind::Updated, "0.41", "0.42"),
            change("libheif", Kind::Added, "", "1.22"),
            change("same", Kind::Rebuilt, "1", "1"),
        ];
        Content::new("Packages".into(), &list, &["mpv".into()])
    }

    fn found(filter: Filter, sought: &str) -> Vec<String> {
        let found = content().found(&Choice { filter, sought: sought.into(), ..Choice::default() });
        found.into_iter().map(|entry| entry.key).collect()
    }

    #[test]
    fn filters_know_what_they_have() {
        let counts = Filter::ALL.map(|filter| content().count(filter));
        assert_eq!(counts, [3, 1, 1, 1, 0]);
    }

    #[test]
    fn filters_and_search_work_together() {
        assert_eq!(found(Filter::Large, ""), ["nettle"]);
        assert_eq!(found(Filter::Built, ""), ["mpv"]);
        assert_eq!(found(Filter::All, " MP"), ["mpv"]);
        assert!(found(Filter::Large, "mpv").is_empty());
        // A filter from another list that has nothing here would hide everything.
        assert_eq!(found(Filter::Gone, "").len(), 3);
    }

    #[test]
    fn a_big_jump_is_another_first_number() {
        assert_eq!((first("26.3.2"), first("2-rc1"), first("")), ("26", "2", ""));
        assert!(!Filter::Large.takes(&change("a", Kind::Updated, "1.9", "1.10"), &BTreeSet::new()));
        assert!(!Filter::Large.takes(&change("a", Kind::Added, "", "1.10"), &BTreeSet::new()));
        // One of several is enough, and one that is only gone is no jump.
        assert!(Filter::Large.takes(&change("a", Kind::Updated, "1.9, 2.1", "1.9.1, 3.0"), &BTreeSet::new()));
        assert!(!Filter::Large.takes(&change("a", Kind::Updated, "1.9, 2.1", "2.2"), &BTreeSet::new()));
    }
}
