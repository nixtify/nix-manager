//! Programs that somebody installed without the configuration, and the search for new ones.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use gtk::{Align, glib, prelude::*};

use super::{
    App, Page, sheets,
    widgets::{
        Section, background, badge, button, clear, column, dock, empty, icon_button, label, line, paragraph,
        spinner, text_button,
    },
    words,
};
use crate::engine::{index::Index, lock::Origin};

/// How many results are worth looking at. A better word helps more than a longer list.
const RESULTS: usize = 40;

/// The field and what it found. It stays the same widget, so that nothing disturbs somebody who types.
pub struct Search {
    entry: gtk::SearchEntry,
    results: gtk::Box,
    /// Grows with every letter, so that a slow answer never replaces a newer one.
    turn: Cell<u32>,
    found: RefCell<Vec<Found>>,
    waiting: Cell<bool>,
}

#[derive(Clone)]
struct Found {
    attribute: String,
    version: String,
    description: String,
    page: String,
    is_free: bool,
    is_blocked: bool,
}

impl App {
    /// The list of packages that new programs come from.
    fn channel(&self) -> String {
        let origin = Origin::from_url(&self.settings.borrow().programs.address());
        origin.branch().unwrap_or("nixos-unstable").to_string()
    }

    /// Goes to the page and puts the cursor into the search.
    pub(super) fn search_programs(self: &Rc<Self>) {
        self.go(Page::Programs);
        self.search_field().entry.grab_focus();
    }

    fn search_field(self: &Rc<Self>) -> &Search {
        self.search.get_or_init(|| {
            let entry = gtk::SearchEntry::builder()
                .placeholder_text("Search in all packages of Nixpkgs")
                .hexpand(true)
                .build();
            let results = column(16.0);
            let app = Rc::downgrade(self);
            entry.connect_changed(move |entry| {
                let Some(app) = app.upgrade() else { return };
                app.choices.borrow_mut().query = entry.text().trim().to_string();
                let turn = app.search_field().turn.get() + 1;
                app.search_field().turn.set(turn);
                // A short pause, so that not every letter is a search of its own.
                glib::timeout_add_local_once(Duration::from_millis(90), move || {
                    if app.search_field().turn.get() == turn {
                        app.search_now();
                    }
                });
            });
            Search {
                entry,
                results,
                turn: Cell::new(0),
                found: RefCell::default(),
                waiting: Cell::new(false),
            }
        })
    }

    fn search_now(self: &Rc<Self>) {
        let query = self.choices.borrow().query.clone();
        let search = self.search_field();
        if query.is_empty() {
            search.found.borrow_mut().clear();
            show_results(self);
            return;
        }
        let turn = search.turn.get();
        let channel = self.channel();
        let known = self.slow.borrow().index.clone().filter(|(name, _)| *name == channel);
        let known = known.map(|(_, index)| index);
        if known.is_none() {
            search.waiting.set(true);
            show_results(self);
        }
        let app = Rc::clone(self);
        background(
            move || {
                let index = match known.or_else(|| Index::recall(&channel)) {
                    Some(index) => index,
                    None => Index::update(&channel)?,
                };
                let found: Vec<Found> = index
                    .search(&query, RESULTS)
                    .into_iter()
                    .map(|one| Found {
                        attribute: one.attribute.into(),
                        version: one.version.into(),
                        description: one.description.into(),
                        page: one.page.into(),
                        is_free: one.is_free,
                        is_blocked: one.is_blocked,
                    })
                    .collect();
                Ok((channel, index, found))
            },
            move |result: anyhow::Result<(String, Arc<Index>, Vec<Found>)>| {
                let search = app.search_field();
                search.waiting.set(false);
                match result {
                    Ok((channel, index, found)) => {
                        app.slow.borrow_mut().index = Some((channel, index));
                        if search.turn.get() == turn {
                            search.found.replace(found);
                        }
                    }
                    Err(error) => app.tell(format!("Cannot search: {error}"), true),
                }
                show_results(&app);
            },
        );
    }

    pub(super) fn open_page(self: &Rc<Self>, address: &str) {
        // Descriptions come from the internet, so only ordinary web pages are opened.
        if !address.starts_with("https://") && !address.starts_with("http://") {
            return;
        }
        let come_back = self.step_aside();
        let app = Rc::clone(self);
        gtk::UriLauncher::new(address).launch(
            gtk::Window::NONE,
            gtk::gio::Cancellable::NONE,
            move |result| {
                if let Err(error) = result {
                    come_back();
                    app.tell(format!("Cannot open the page: {error}"), true);
                }
                // The browser is what somebody wants to see now, so the panel stays away.
            },
        );
    }
}

pub fn fill(app: &Rc<App>, content: &gtk::Box) {
    let search = app.search_field();
    // The field stays where it is, and only what is below it is written anew.
    if search.entry.parent().is_none_or(|parent| parent != *content) {
        clear(content);
        search.entry.unparent_from_box();
        search.results.unparent_from_box();
        let words = column(4.0);
        words.append(&paragraph("Programs", &["title"]));
        let text = "Installed for your user only. The configuration of the system stays as it is.";
        words.append(&paragraph(text, &["dim"]));
        content.append(&words);
        content.append(&search.entry);
        content.append(&search.results);
    }
    news(app);
    show_results(app);
}

/// Offers to update everything that has something new.
fn news(app: &Rc<App>) {
    let names: Vec<String> = app.data.borrow().program_news.keys().cloned().collect();
    if names.is_empty() {
        return;
    }
    let title = format!("{} can be updated", words::count(names.len(), "program"));
    let row = dock(&title, &names.join(", "));
    let updating = Rc::clone(app);
    let update =
        button("download", "Update all", &["primary"], move || updating.update_programs(names.clone()));
    update.set_sensitive(!app.is_working());
    row.append(&update);
    app.dock(&row);
}

/// A widget that lives longer than its page has to leave the old one first.
trait Leave {
    fn unparent_from_box(&self);
}

impl<T: IsA<gtk::Widget>> Leave for T {
    fn unparent_from_box(&self) {
        if let Some(parent) = self.parent().and_downcast::<gtk::Box>() {
            parent.remove(self);
        }
    }
}

fn show_results(app: &Rc<App>) {
    let search = app.search_field();
    clear(&search.results);
    if app.choices.borrow().query.is_empty() {
        installed(app, &search.results);
        history(app, &search.results);
        return;
    }
    if search.waiting.get() {
        let row = line(10.0);
        row.append(&spinner());
        row.append(&label("Getting the list of packages", &["dim"]));
        search.results.append(&row);
        return;
    }
    let found = search.found.borrow();
    if found.is_empty() {
        let text = "Try another word, or the name of the command.";
        search.results.append(&empty("search", "Nothing with this name", text));
        return;
    }
    let section = Section::new(&search.results, "Packages");
    for one in found.iter() {
        section.add(&result(app, one));
    }
}

fn result(app: &Rc<App>, one: &Found) -> gtk::Box {
    let data = app.data.borrow();
    let is_mine = data.programs.iter().any(|program| program.short() == one.attribute);
    let is_in_system =
        app.slow.borrow().installed.as_ref().is_some_and(|packages| packages.1.contains(&one.attribute));
    let row = line(12.0);
    row.add_css_class("line");
    let words = column(2.0);
    words.set_hexpand(true);
    let head = line(8.0);
    head.append(&label(&one.attribute, &[]));
    head.append(&label(&one.version, &["caption", "version"]));
    if !one.is_free {
        head.append(&badge("Not free software", ""));
    }
    if is_in_system && !is_mine {
        head.append(&badge("In your system", "mild"));
    }
    words.append(&head);
    if !one.description.is_empty() {
        words.append(&label(&one.description, &["caption"]));
    }
    row.append(&words);
    if !one.page.is_empty() {
        let (opening, page) = (Rc::clone(app), one.page.clone());
        row.append(&icon_button("link", "Open its web page", move || opening.open_page(&page)));
    }

    let busy =
        app.job.borrow().as_ref().is_some_and(|job| job.title == format!("Installing {}", one.attribute));
    if busy {
        row.append(&spinner());
    } else if is_mine {
        row.append(&badge("Installed", "good"));
    } else if one.is_blocked {
        row.append(&badge("Broken or unsafe", "stale"));
    } else {
        let (adding, wanted) = (Rc::clone(app), one.clone());
        let add = button("plus", "Install", &[], move || install(&adding, &wanted));
        add.set_sensitive(!app.is_working());
        row.append(&add);
    }
    row
}

fn install(app: &Rc<App>, one: &Found) {
    if one.is_free {
        app.add_program(&one.attribute, false);
        return;
    }
    let (adding, name) = (Rc::clone(app), one.attribute.clone());
    let text = "It is not free software. Nix only installs it if you agree to that.";
    let title = format!("Install {name}?");
    sheets::ask(app, &title, text, "Install", move || adding.add_program(&name, true));
}

fn installed(app: &Rc<App>, content: &gtk::Box) {
    let data = app.data.borrow();
    if data.programs.is_empty() {
        let text = "What you install here is listed on this page.";
        content.append(&empty("box", "No programs installed yet", text));
        return;
    }
    let news = &data.program_news;
    let section = Section::new(content, "Installed");
    for one in &data.programs {
        let detail = match news.get(&one.name) {
            Some(Some(version)) => format!("{} → {version}", one.version),
            Some(None) => format!("{}, a newer one may exist", one.version),
            None => one.version.clone(),
        };
        let row = super::widgets::row("box", &one.name, &detail);
        if news.contains_key(&one.name) {
            row.append(&badge("Update", "new"));
            let (updating, name) = (Rc::clone(app), one.name.clone());
            let update = icon_button("download", "Update this program", move || {
                updating.update_programs(vec![name.clone()]);
            });
            update.set_sensitive(!app.is_working());
            row.append(&update);
        }
        let (asking, name) = (Rc::clone(app), one.name.clone());
        let remove = icon_button("delete", "Remove", move || {
            let (removing, gone) = (Rc::clone(&asking), name.clone());
            let title = format!("Remove {name}?");
            let text = "Its settings and your files stay. The history on this page can bring it back.";
            sheets::confirm(&asking, &title, text, "Remove", move || removing.remove_program(&gone));
        });
        remove.set_sensitive(!app.is_working());
        row.append(&remove);
        section.add(&row);
    }
}

fn history(app: &Rc<App>, content: &gtk::Box) {
    let data = app.data.borrow();
    if data.history.len() < 2 {
        return;
    }
    let section = Section::new(content, "History");
    for one in data.history.iter().take(6) {
        let changes = match one.changes.as_slice() {
            [] => "Nothing changed".into(),
            [first, second, third, rest @ ..] if !rest.is_empty() => {
                format!("{first}, {second}, {third} and {} more", rest.len())
            }
            some => some.join(", "),
        };
        let row = super::widgets::row("clock", &changes, &words::date(one.created));
        if one.is_current {
            row.append(&badge("Now", "mild"));
        } else {
            let (going, number) = (Rc::clone(app), one.number);
            let back = text_button("Go back", &[], move || going.restore_programs(number));
            back.set_valign(Align::Center);
            back.set_sensitive(!app.is_working());
            row.append(&back);
        }
        section.add(&row);
    }
}
