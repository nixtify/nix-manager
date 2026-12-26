//! All folders of `~/.config`, in groups that say where they are.

use std::{cell::RefCell, ffi::OsString, rc::Rc};

use gtk::{Align, pango::EllipsizeMode, prelude::*};

use super::{
    super::{
        App,
        list::{List, Row},
        page::What,
        pane::Pane,
        seek::Seek,
        widgets::{empty, icon, label, line, set_class, set_text, waiting},
        words,
    },
    footer::source,
};
use crate::engine::{
    dots::{Caution, Folder, Standing, State},
    explain::Problem,
};

/// Folders that stand together, in this order. What is only here comes last, because it is the longest part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Shared,
    Elsewhere,
    Own,
}

impl Group {
    const ALL: [Self; 3] = [Self::Shared, Self::Elsewhere, Self::Own];

    fn of(folder: &Folder) -> Self {
        match folder.standing {
            Standing::Linked if folder.is_ignored => Self::Own,
            Standing::Linked | Standing::Gone => Self::Shared,
            Standing::Unused | Standing::Double | Standing::Coming => Self::Elsewhere,
            Standing::Elsewhere { is_in_repository: true, .. } => Self::Elsewhere,
            Standing::Here | Standing::Elsewhere { .. } => Self::Own,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Shared => "In your repository",
            Self::Elsewhere => "Not used here",
            Self::Own => "Only on this computer",
        }
    }
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq)]
enum Entry {
    /// With the number of folders below it.
    Title(Group, usize),
    Folder(Item),
}

#[derive(Clone, Debug, PartialEq)]
struct Item {
    name: OsString,
    shown: String,
    fact: String,
    /// Whether somebody has to do something about it.
    is_urgent: bool,
    /// Whether this computer shares it.
    is_shared: bool,
}

/// All folders whose name fits, below the name of their group.
fn entries(state: &State, sought: &str) -> Vec<Entry> {
    let sought = sought.trim().to_lowercase();
    let fits = |folder: &&Folder| folder.name.to_string_lossy().to_lowercase().contains(&sought);
    let mut entries = Vec::new();
    for group in Group::ALL {
        let own = state.folders.iter().filter(|folder| Group::of(folder) == group).filter(fits);
        let own: Vec<_> = own.map(|folder| Entry::Folder(Item::new(folder, state))).collect();
        if !own.is_empty() {
            entries.push(Entry::Title(group, own.len()));
            entries.extend(own);
        }
    }
    entries
}

impl Item {
    fn new(folder: &Folder, state: &State) -> Self {
        let is_urgent = state.traffic.conflicts.iter().any(|file| file.starts_with(&folder.name));
        Self {
            name: folder.name.clone(),
            shown: folder.name.to_string_lossy().into(),
            fact: if is_urgent { "on both sides".into() } else { fact(folder, state) },
            is_urgent: is_urgent || folder.standing == Standing::Gone,
            is_shared: Group::of(folder) == Group::Shared,
        }
    }
}

/// The one thing that is worth to know about a folder, in a few words.
fn fact(folder: &Folder, state: &State) -> String {
    let waiting = || {
        let own = state.traffic.waiting.iter().filter(|change| change.app() == folder.name);
        source(&own.cloned().collect::<Vec<_>>())
    };
    match (&folder.standing, folder.unsent, folder.waiting) {
        (Standing::Gone, ..) => "deleted".into(),
        (Standing::Coming, ..) => format!("new {}", waiting()),
        (_, 0, count @ 1..) => format!("{count} {}", waiting()),
        (_, count @ 1.., 0) => words::count(count, "change"),
        (_, here @ 1.., there @ 1..) => format!("{here} here, {there} {}", waiting()),
        (Standing::Double, ..) => "has its own here".into(),
        (Standing::Elsewhere { is_broken: true, .. }, ..) => "broken link".into(),
        (Standing::Elsewhere { .. }, ..) => "link".into(),
        (Standing::Here, ..) => folder.cautions.first().map_or("", caution).into(),
        (Standing::Linked, ..) if folder.is_ignored => "ignored by Git".into(),
        _ => String::new(),
    }
}

/// Why nobody should share a folder, in two words. The rest is said when somebody chooses it.
fn caution(caution: &Caution) -> &'static str {
    match caution {
        Caution::Secret(..) | Caution::Login(_) | Caution::KeepsLogins => "logins",
        Caution::OwnRepository(_) => "own repository",
        Caution::FromNix(_) => "from your system",
        Caution::Cache(_) | Caution::Database(_) | Caution::TooLarge(_) | Caution::Endless => {
            "not only settings"
        }
    }
}

struct FolderRow {
    widget: gtk::Box,
    symbol: gtk::DrawingArea,
    name: gtk::Label,
    /// From the name of a group to its number, so that everybody sees where one ends.
    rule: gtk::Separator,
    fact: gtk::Label,
}

impl FolderRow {
    fn new() -> Self {
        let widget = line(12.0);
        widget.add_css_class("folder");
        let (symbol, name, fact) = (icon("folder"), label("", &[]), label("", &["caption"]));
        let rule = gtk::Separator::new(gtk::Orientation::Horizontal);
        rule.set_hexpand(true);
        fact.set_ellipsize(EllipsizeMode::None);
        for part in
            [symbol.upcast_ref::<gtk::Widget>(), name.upcast_ref(), rule.upcast_ref(), fact.upcast_ref()]
        {
            widget.append(part);
        }
        Self { widget, symbol, name, rule, fact }
    }
}

impl Row for FolderRow {
    type Of = Entry;

    fn key(of: &Entry) -> &str {
        match of {
            // No folder has a slash in its name.
            Entry::Title(Group::Shared, _) => "/shared",
            Entry::Title(Group::Elsewhere, _) => "/elsewhere",
            Entry::Title(Group::Own, _) => "/own",
            Entry::Folder(item) => &item.shown,
        }
    }

    fn is_title(of: &Entry) -> bool {
        matches!(of, Entry::Title(..))
    }

    fn widget(&self) -> gtk::Widget {
        self.widget.clone().upcast()
    }

    fn show(&self, of: &Entry) {
        let is_title = Self::is_title(of);
        self.symbol.set_visible(!is_title);
        self.rule.set_visible(is_title);
        self.name.set_hexpand(!is_title);
        // A title belongs to what is below it.
        let place = if is_title { Align::End } else { Align::Center };
        self.name.set_valign(place);
        self.fact.set_valign(place);
        self.rule.set_valign(place);
        let (name, fact, is_urgent, is_faint) = match of {
            Entry::Title(group, count) => (group.name(), count.to_string(), false, false),
            Entry::Folder(item) => (&*item.shown, item.fact.clone(), item.is_urgent, !item.is_shared),
        };
        set_text(&self.name, name);
        set_text(&self.fact, &fact);
        set_class(&self.fact, "bad", is_urgent);
        set_class(&self.widget, "faint", is_faint);
    }
}

/// Why there is no list.
#[derive(Clone, PartialEq)]
enum Reason {
    Reading,
    Trouble(Problem),
    NoFolders,
    NotFound,
}

pub struct Folders {
    pub pane: Pane,
    seek: Seek,
    list: List<FolderRow>,
    shows: RefCell<Vec<Entry>>,
    reason: RefCell<Option<Reason>>,
}

impl Folders {
    /// `opened` runs when somebody wants to see what is in the chosen folder.
    pub fn new(app: &Rc<App>, opened: impl Fn() + 'static) -> Self {
        let pane = Pane::new("Folders");
        let seeking = Rc::clone(app);
        let seek = Seek::new("Find a folder", move |text| {
            seeking.choices.borrow_mut().dots.query = text.into();
            seeking.dots_changed(What::CHOICE);
        });
        let list = List::new(200.0, 1, FolderRow::new);
        let choosing = Rc::clone(app);
        list.when_chosen(move |entry| {
            // A folder that is hidden by the search is still the chosen one.
            if let Some(Entry::Folder(item)) = entry {
                choosing.choose_dots(Some(item.name.clone()), None);
            }
        });
        list.when_opened(move |_| opened());
        list.open_at_once();
        pane.add_row(&seek.widget);
        pane.set_content(&list.widget);
        Self { pane, seek, list, shows: RefCell::default(), reason: RefCell::default() }
    }

    pub fn update(&self, app: &App) {
        let (query, folder) = {
            let choice = &app.choices.borrow().dots;
            (choice.query.clone(), choice.folder.clone())
        };
        self.seek.set(&query);
        let known = app.dots.borrow();
        let entries = known.state.as_ref().map(|state| entries(state, &query)).unwrap_or_default();
        let reason = match &known.state {
            _ if !entries.is_empty() => None,
            None => Some(Reason::Reading),
            Some(state) if state.folders.is_empty() => {
                Some(state.problem.clone().map_or(Reason::NoFolders, Reason::Trouble))
            }
            Some(_) => Some(Reason::NotFound),
        };
        if *self.shows.borrow() != entries {
            self.shows.replace(entries.clone());
            self.list.set(entries);
        }
        self.list.choose(folder.as_ref().map(|name| name.to_string_lossy()).as_deref());
        if *self.reason.borrow() != reason {
            self.pane.say(reason.as_ref().map(words_of).as_ref());
            self.reason.replace(reason);
        }
    }
}

fn words_of(reason: &Reason) -> gtk::Widget {
    match reason {
        Reason::Reading => waiting("Looking at your folders").upcast(),
        Reason::Trouble(problem) => empty("alert", &problem.title, &problem.text()).upcast(),
        Reason::NoFolders => empty("folder", "Nothing yet", "There is no folder in ~/.config.").upcast(),
        Reason::NotFound => empty("folder", "Nothing found", "No folder has a name like this.").upcast(),
    }
}

#[cfg(test)]
mod tests {
    use super::{super::look::sample, *};

    fn state() -> State {
        let folder = |name: &str, standing| Folder::plain(name, standing);
        State {
            folders: vec![
                folder("btop", Standing::Here),
                folder("foot", Standing::Linked),
                folder("new", Standing::Coming),
                folder("nvim", Standing::Gone),
                folder("rofi", Standing::Double),
            ],
            ..State::default()
        }
    }

    fn shown(entry: &Entry) -> &str {
        match entry {
            Entry::Title(group, _) => group.name(),
            Entry::Folder(item) => &item.shown,
        }
    }

    #[test]
    fn folders_stand_below_the_name_of_their_group() {
        let all = entries(&state(), "");
        let names = [
            "In your repository",
            "foot",
            "nvim",
            "Not used here",
            "new",
            "rofi",
            "Only on this computer",
            "btop",
        ];
        assert_eq!(all.iter().map(shown).collect::<Vec<_>>(), names);
        // No name of a group without a folder in it.
        let found = entries(&state(), " FO ");
        assert_eq!(found.iter().map(shown).collect::<Vec<_>>(), ["In your repository", "foot"]);
        assert!(entries(&state(), "nothing").is_empty());
    }

    #[test]
    fn each_folder_has_one_fact() {
        let mut state = state();
        state.traffic.waiting = vec![sample("foot/x", Some("laptop")), sample("new/x", Some("laptop"))];
        let fact = |state: &State, name: &str| {
            let folder = state.folders.iter().find(|folder| folder.name == name).unwrap();
            let item = Item::new(folder, state);
            (item.fact, item.is_urgent)
        };
        for (name, wanted, is_urgent) in [
            ("btop", "", false),
            ("foot", "", false),
            ("new", "new from laptop", false),
            ("nvim", "deleted", true),
            ("rofi", "has its own here", false),
        ] {
            assert_eq!(fact(&state, name), (wanted.into(), is_urgent));
        }
        (state.folders[1].unsent, state.folders[1].waiting) = (2, 0);
        assert_eq!(fact(&state, "foot").0, "2 changes");
        state.folders[1].waiting = 1;
        assert_eq!(fact(&state, "foot").0, "2 here, 1 from laptop");
        state.traffic.conflicts = vec!["foot/x".into()];
        assert_eq!(fact(&state, "foot"), ("on both sides".into(), true));
        state.folders[0].cautions = vec![Caution::KeepsLogins];
        assert_eq!(fact(&state, "btop").0, "logins");
    }

    #[test]
    fn what_git_ignores_is_only_on_this_computer() {
        let mut state = state();
        state.folders.truncate(2);
        state.folders[1].is_ignored = true;
        let names = ["Only on this computer", "btop", "foot"];
        assert_eq!(entries(&state, "").iter().map(shown).collect::<Vec<_>>(), names);
        assert_eq!(fact(&state.folders[1], &state), "ignored by Git");
    }
}
