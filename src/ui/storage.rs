//! What is in the store, and how to get some of the room back.

mod content;
mod gains;
mod parts;

use std::{cell::RefCell, rc::Rc};

use anyhow::Result;
use gtk::{Align, glib, prelude::*};

use super::{
    App,
    arrangement::Arrangement,
    bar::{Action, Bar},
    head::Head,
    mosaic::Plan,
    page::{Living, Page, What},
    pane::Pane,
    widgets::{background, button, column, empty, label, line, spinner},
    words,
};
use crate::{
    engine::{
        check::now,
        explain::Problem,
        links::{self, Link},
        storage::Disk,
        usage::{Part, SMALL, Usage},
    },
    paths,
};
use content::Content;
use gains::Gains;
use parts::Parts;

/// The bar, what is in the chosen part of it, and what gives room back.
const PLANS: [Plan; 2] =
    [Plan { from: 700.0, map: &["bb", "CG"] }, Plan { from: 0.0, map: &["b", "=", "*"] }];
/// The pane that a choice in the bar opens, where it is a tab.
const CONTENT: char = 'c';
/// So many names have room in a line.
const NAMES: usize = 3;
/// After so many seconds, whoever comes to the page gets new numbers.
const OLD: i64 = 600;

pub struct Storage {
    app: Rc<App>,
    panes: Arrangement,
    head: Head,
    parts: Parts,
    content: Content,
    gains: Gains,
}

impl Storage {
    pub fn new(app: &Rc<App>) -> Self {
        let measuring = Rc::clone(app);
        let hint = "Look into the store again";
        let head = Head::new().action("refresh", "Measure", hint, move || measuring.weigh_again());
        let (parts, content, gains) = (Parts::new(app), Content::new(), Gains::new(app));
        let panes = Arrangement::new(app, Page::Storage, &PLANS);
        panes.set_head(&head.widget);
        panes.put('b', "In the store", &parts.pane);
        panes.put(CONTENT, "What is in it", &content.pane);
        panes.put('g', "Get more room", &gains.pane);
        Self { app: Rc::clone(app), panes, head, parts, content, gains }
    }
}

impl Living for Storage {
    fn widget(&self) -> gtk::Widget {
        self.panes.widget()
    }

    fn update(&self, _: What) {
        let app = &self.app;
        let (data, is_busy) = (app.data.borrow(), app.busy.weighing.get());
        let trouble = app.busy.unreadable.borrow().as_ref().map(|problem| problem.title.clone());
        self.head.show(&title(&data.usage), &note(&data.usage, data.disk, is_busy, trouble));
        self.head.set_busy(is_busy);
        self.panes.follow();
        self.parts.update(app);
        self.content.update(app);
        self.gains.update(app);
        let is_unknown = app.slow.borrow().store.is_none() && app.busy.unreadable.borrow().is_none();
        if data.is_loaded && is_unknown && !is_busy {
            // Not right now, because it brings the page in line again.
            let app = Rc::clone(app);
            glib::idle_add_local_once(move || app.weigh());
        }
    }

    fn bar(&self) -> Bar {
        let app = &self.app;
        let (data, choices) = (app.data.borrow(), app.choices.borrow());
        let (free, is_known) = (data.usage.free, data.usage.total > 0);
        let cleaning = Rc::clone(app);
        let clean = Action::new("sparkles", "Clean up", move || cleaning.clean_up())
            .hint("Deletes everything that nothing needs, and nothing else")
            .ready(!app.is_working() && (free >= SMALL || !is_known));
        let can_go = format!("{} can go", words::size(free));
        let bar = match choices.let_go.last() {
            Some(removed) => {
                let going = Rc::clone(app);
                let undo = Action::new("restore", "Undo", move || going.take_back())
                    .hint("Makes the link again. That works until the next clean up")
                    .ready(!app.is_working() && !app.busy.weighing.get());
                Bar::new(format!("Let go of {}", name(&removed.link)), can_go).action(undo)
            }
            None if !is_known => Bar::new("Clean up", "Deletes what nothing needs"),
            None if free < SMALL => Bar::new("Nothing to clean up", "Something needs all of it"),
            None => Bar::new(can_go, "Your system and the ways back stay"),
        };
        bar.action(clean.best())
    }

    fn shown(&self, is_shown: bool) {
        let is_old = now() - self.app.data.borrow().usage.time > OLD;
        if is_shown && is_old && self.app.slow.borrow().store.is_some() {
            let app = Rc::clone(&self.app);
            glib::idle_add_local_once(move || app.weigh_again());
        }
    }
}

fn title(usage: &Usage) -> String {
    match usage.total {
        0 => "Storage".into(),
        total => format!("Nix uses {}", words::size(total)),
    }
}

/// The most important first, because a small window cuts off the end.
fn note(usage: &Usage, disk: Option<Disk>, is_busy: bool, trouble: Option<String>) -> String {
    let before =
        usage.before.map(|before| format!("It was {} before the clean up", words::size(before.total)));
    let measured = match usage.time {
        _ if is_busy => Some("Measuring".to_string()),
        0 => None,
        time => Some(format!("Measured {}", words::ago(time))),
    };
    // Without any numbers, the panes say it.
    let trouble = trouble.filter(|_| usage.total > 0);
    let disk = disk.map(|disk| format!("{} free on the disk", words::size(disk.left)));
    [trouble, before, measured, disk].into_iter().flatten().collect::<Vec<_>>().join(". ")
}

/// A link as people know it: "~/tool/result", or "~/tool" for the shell of a project.
fn name(link: &Link) -> String {
    if let Some(project) = link.shell() {
        return paths::display(project);
    }
    let first = link.places.first().map(|place| paths::display(place)).unwrap_or_default();
    match link.places.len() {
        0 | 1 => first,
        count => format!("{first} and {} more", count - 1),
    }
}

/// "firefox, mesa, llvm and 12 more"
fn listed(names: &[String]) -> String {
    let first = names.iter().take(NAMES).cloned().collect::<Vec<_>>().join(", ");
    match names.len().saturating_sub(NAMES) {
        0 => first,
        more => format!("{first} and {} more", words::thousands(more)),
    }
}

/// Why a pane has nothing to list.
#[derive(Clone, Debug, PartialEq)]
enum Silence {
    Looking,
    Broken(Problem),
    /// There is nothing, and that is good. A title and a reason.
    Nothing(&'static str, &'static str),
}

impl Silence {
    /// `None` if something is known about the store.
    fn of(app: &App) -> Option<Self> {
        if app.data.borrow().usage.total > 0 {
            return None;
        }
        Some(app.busy.unreadable.borrow().clone().map_or(Self::Looking, Self::Broken))
    }

    fn words(&self, app: &Rc<App>) -> gtk::Widget {
        match self {
            Self::Looking => {
                let row = line(10.0);
                row.set_halign(Align::Center);
                row.append(&spinner());
                row.append(&label("Looking into the store", &["dim"]));
                row.upcast()
            }
            Self::Nothing(title, reason) => empty("box", title, reason).upcast(),
            Self::Broken(problem) => {
                let whole = column(0.0);
                // Its advice is about the report of a job, and this is none.
                whole.append(&empty("alert", &problem.title, &problem.reason));
                let trying = Rc::clone(app);
                let again = button("refresh", "Try again", &[], move || trying.weigh_again());
                again.set_halign(Align::Center);
                whole.append(&again);
                whole.upcast()
            }
        }
    }
}

/// What a pane says in place of its list. It is only written anew when it is something else.
struct Quiet(RefCell<Option<Silence>>);

impl Quiet {
    fn new() -> Self {
        Self(RefCell::default())
    }

    fn say(&self, app: &Rc<App>, pane: &Pane, silence: Option<Silence>) {
        if *self.0.borrow() != silence {
            pane.say(silence.as_ref().map(|silence| silence.words(app)).as_ref());
            self.0.replace(silence);
        }
    }
}

impl App {
    fn choose_part(self: &Rc<Self>, part: Part) {
        let mut choices = self.choices.borrow_mut();
        choices.part = part;
        choices.tabs.insert(Page::Storage, CONTENT);
        drop(choices);
        self.changed_on(&[Page::Storage], What::CHOICE);
    }

    /// Removes the links of a build. The build itself stays until somebody cleans up.
    fn let_go_of(self: &Rc<Self>, link: Link) {
        self.change_links(
            move || links::remove(&link),
            |app, removed| {
                let link = removed.link.clone();
                app.choices.borrow_mut().let_go.push(removed);
                app.weigh_changed(move |store| store.without(&link));
            },
        );
    }

    /// Makes the links again that were removed last.
    fn take_back(self: &Rc<Self>) {
        let Some(removed) = self.choices.borrow().let_go.last().cloned() else { return };
        self.change_links(
            move || removed.put_back().map(|()| removed),
            |app, removed| {
                app.choices.borrow_mut().let_go.retain(|other| *other != removed);
                app.weigh_changed(move |store| store.with(&removed.link));
            },
        );
    }

    fn change_links<T: Send + 'static>(
        self: &Rc<Self>,
        change: impl FnOnce() -> Result<T> + Send + 'static,
        then: impl FnOnce(&Rc<Self>, T) + 'static,
    ) {
        let app = Rc::clone(self);
        background(change, move |result| match result {
            Ok(changed) => then(&app, changed),
            Err(error) => {
                let problem = Problem::of(&error);
                app.tell(format!("{}. {}", problem.title, problem.text()), true);
                // Something is not as the page says.
                app.weigh_again();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::usage::Before;

    #[test]
    fn the_head_says_how_old_its_numbers_are() {
        let disk = Some(Disk { size: 770_000_000_000, left: 385_000_000_000 });
        let mut usage = Usage { total: 71_200_000_000, time: now() - 300, ..Usage::default() };
        assert_eq!(title(&usage), "Nix uses 71.2 GB");
        assert_eq!(note(&usage, disk, false, None), "Measured 5 minutes ago. 385.0 GB free on the disk");
        assert_eq!(note(&usage, disk, true, None), "Measuring. 385.0 GB free on the disk");
        let trouble = Some("Nix says nothing".into());
        assert_eq!(note(&usage, None, false, trouble), "Nix says nothing. Measured 5 minutes ago");
        usage.before = Some(Before { time: now(), total: 90_000_000_000 });
        assert_eq!(note(&usage, None, true, None), "It was 90.0 GB before the clean up. Measuring");
        assert_eq!(
            (title(&Usage::default()), note(&Usage::default(), None, false, Some("No".into()))),
            ("Storage".into(), "".into())
        );
    }

    #[test]
    fn links_have_short_names() {
        let link =
            |places: &[&str]| Link { places: places.iter().map(Into::into).collect(), ..Link::default() };
        assert_eq!(name(&link(&["/srv/tool/result"])), "/srv/tool/result");
        assert_eq!(name(&link(&["/srv/tool/.direnv/flake-profile", "/srv/tool/.direnv/b"])), "/srv/tool");
        assert_eq!(
            name(&link(&["/srv/a/result", "/srv/b/result", "/srv/c/result"])),
            "/srv/a/result and 2 more"
        );
    }
    #[test]
    fn long_lists_are_short() {
        let names: Vec<String> = ["a", "b", "c", "d", "e"].map(String::from).into();
        assert_eq!(listed(&names), "a, b, c and 2 more");
        assert_eq!((listed(&names[..2]), listed(&[])), ("a, b".into(), String::new()));
    }
}
