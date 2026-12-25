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
        diff::{newer, sign},
        generations::{self, Difference},
        list::{List, Row},
        outlook::Outlook,
        page::{Page, What},
        pane::Pane,
        seek::Seek,
        widgets::{Wrap, column, empty, label, line, paragraph, px, set_class, set_text, spinner},
    },
    Act, last_time,
};
use crate::engine::{
    explain::Problem,
    store::{Change, Kind},
};

/// How wide a row has to be at 100%, before there are two of them side by side.
const WIDTH: f32 = 340.0;
/// Letters of a version that have room in a column. Longer ones lose their middle.
const VERSION: (usize, usize) = (8, 14);

/// Lines of what Nix said about an update that would not work.
const EXCERPT: i32 = 8;

/// What somebody looks for among the packages. It stays while the window is closed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    filter: Filter,
    sought: String,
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
            Self::Large => change.kind == Kind::Updated && first(&change.before) != first(&change.after),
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

    fn found(&self, choice: &Choice) -> Vec<Change> {
        // What was chosen for another list can have nothing in this one.
        let filter = if self.count(choice.filter) > 0 { choice.filter } else { Filter::All };
        let sought = choice.sought.trim().to_lowercase();
        let is_found = |change: &&Change| {
            filter.takes(change, &self.built_here) && change.name.to_lowercase().contains(&sought)
        };
        self.list.iter().filter(is_found).cloned().collect()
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
    /// Letters of the old and the new version, so that all rows line up.
    widths: Rc<Cell<(usize, usize)>>,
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
        let widths = Rc::new(Cell::new((VERSION.0, VERSION.0)));
        let own = Rc::clone(&widths);
        let list = List::new(WIDTH, 2, move || Package::new(&own));
        pane.set_content(&list.widget);
        Self {
            pane,
            app: Rc::clone(app),
            chips,
            filters,
            seek,
            list,
            widths,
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
            self.widths.set(widths(&content.list));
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
        let is_other = self.choice.replace(choice.clone()) != choice;
        if is_new || is_other {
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
            Reason::Waiting(text) => {
                let row = line(10.0);
                row.set_halign(Align::Center);
                row.append(&spinner());
                row.append(&label(text, &["dim"]));
                row.upcast()
            }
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

/// Wide enough for nearly all versions. A few long ones would take the room of every name.
fn widths(list: &[Change]) -> (usize, usize) {
    let usual = |version: fn(&Change) -> &str| {
        let mut lengths: Vec<usize> =
            list.iter().map(|change| version(change).chars().count()).filter(|length| *length > 0).collect();
        lengths.sort_unstable();
        lengths.get(lengths.len() * 9 / 10).copied().unwrap_or(0).clamp(VERSION.0, VERSION.1)
    };
    (usual(|change| &change.before), usual(|change| &change.after))
}

/// The row of a package: a sign, its name, and the old and the new version.
struct Package {
    widget: gtk::Box,
    sign: gtk::Label,
    name: gtk::Label,
    before: gtk::Label,
    after: gtk::Label,
    widths: Rc<Cell<(usize, usize)>>,
}

impl Package {
    fn new(widths: &Rc<Cell<(usize, usize)>>) -> Self {
        let widget = gtk::Box::builder()
            .spacing(px(10.0))
            .css_classes(["diff"])
            .accessible_role(gtk::AccessibleRole::ListItem)
            .build();
        let (sign, name) = (label("", &["mono", "sign"]), label("", &[]));
        name.set_hexpand(true);
        let arrow = label("→", &["mono", "quiet"]);
        let [before, after] = [["mono", "quiet"], ["mono", "after"]].map(|classes| label("", &classes));
        after.set_ellipsize(EllipsizeMode::Middle);
        before.set_ellipsize(EllipsizeMode::Middle);
        for part in [&sign, &name, &before, &arrow, &after] {
            widget.append(part);
        }
        Self { widget, sign, name, before, after, widths: Rc::clone(widths) }
    }
}

impl Row for Package {
    type Of = Change;

    fn key(change: &Change) -> &str {
        &change.name
    }

    fn widget(&self) -> gtk::Widget {
        self.widget.clone().upcast()
    }

    fn show(&self, change: &Change) {
        for kind in [Kind::Added, Kind::Removed, Kind::Updated, Kind::Rebuilt] {
            set_class(&self.widget, sign(kind).class, kind == change.kind);
        }
        let sign = sign(change.kind);
        set_text(&self.sign, sign.letter);
        self.sign.set_tooltip_text(Some(sign.word));
        set_text(&self.name, &change.name);
        set_class(&self.name, "dim", !change.is_chosen);
        self.name.set_tooltip_text((!change.is_chosen).then_some("A part of other packages"));
        set_text(&self.before, &change.before);
        if change.after.is_empty() {
            set_text(&self.after, "gone");
        } else {
            self.after.set_markup(&newer(&change.before, &change.after));
        }
        let (old, new) = self.widths.get();
        for (text, version, width) in [(&self.before, &change.before, old), (&self.after, &change.after, new)]
        {
            text.set_width_chars(width as i32);
            text.set_max_width_chars(width as i32);
            text.set_tooltip_text((version.chars().count() > width).then_some(version));
        }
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
        let found = content().found(&Choice { filter, sought: sought.into() });
        found.into_iter().map(|change| change.name).collect()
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
    }

    #[test]
    fn columns_fit_nearly_all_versions() {
        let mut list: Vec<Change> =
            (0..20).map(|at| change(&at.to_string(), Kind::Updated, "1.0", "1.12.3-rc4")).collect();
        list.push(change("long", Kind::Updated, "0-unstable-2026-12-01", "0-unstable-2026-12-24"));
        assert_eq!(widths(&list), (8, 10));
    }
}
