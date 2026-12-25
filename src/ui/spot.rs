//! The place for the job, an entry like those of the pages. It is always there and always as high, whether something is
//! going on or not, so nothing has to make room when a job starts. It says in one word what is going on. The rest is on
//! the page of the job, and in the tooltip.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gtk::{glib, prelude::*};

use super::{
    App, activity,
    bar::{Action, Bar},
    jobs::Job,
    look,
    page::Page,
    widgets::{Slot, icon, label, line, set_class, set_text},
    words,
};
use crate::{
    config::WindowMode,
    engine::{dots::Order, history::Task},
};

/// How long it says that a job is done.
const LINGERS: Duration = Duration::from_secs(8);
/// How long the dots stand still before the next one lights up.
const BLINK: Duration = Duration::from_millis(400);
/// A dot that is not lit.
const FAINT: f64 = 0.25;

/// How a job is called here: its symbol, and a word for each way it can stand.
struct Name {
    symbol: &'static str,
    running: &'static str,
    done: &'static str,
    failed: &'static str,
}

impl Name {
    fn of(task: &Task) -> Self {
        let (symbol, running, done, failed) = match task {
            Task::Prepare { updates, .. } if updates.is_empty() => {
                ("box", "Rebuilding", "Rebuilt", "Rebuild failed")
            }
            Task::Prepare { .. } | Task::UpdatePrograms { .. } => {
                ("download", "Updating", "Updated", "Update failed")
            }
            Task::Activate { now: false, .. } | Task::GoTo { now: false, .. } => {
                ("power", "Preparing", "Prepared", "Next start failed")
            }
            Task::Activate { .. } | Task::GoTo { .. } => ("power", "Switching", "Switched", "Switch failed"),
            Task::Delete { .. } | Task::RemoveProgram { .. } => {
                ("delete", "Removing", "Removed", "Removal failed")
            }
            Task::CleanUp => ("delete", "Cleaning up", "Cleaned up", "Clean up failed"),
            Task::Optimise => ("link", "Optimising", "Optimised", "Optimise failed"),
            Task::Pull => ("branch", "Pulling", "Pulled", "Pull failed"),
            Task::AddProgram { .. } => ("download", "Installing", "Installed", "Install failed"),
            Task::RestorePrograms { .. } => ("restore", "Restoring", "Restored", "Restore failed"),
            Task::SetSplash { .. } => ("monitor", "Changing", "Changed", "Change failed"),
            Task::Dots(Order::Sync(_)) => ("link", "Syncing", "Synced", "Sync failed"),
            Task::Dots(_) => ("link", "Changing", "Changed", "Change failed"),
            Task::SignIn => ("link", "Signing in", "Signed in", "Sign in failed"),
            Task::Unknown => ("flake", "Working", "Done", "Job failed"),
        };
        Self { symbol, running, done, failed }
    }
}

/// "Update failed", in the words of the place for the job.
pub fn failed(task: &Task) -> &'static str {
    Name::of(task).failed
}

/// The one thing that matters most about jobs right now.
struct News {
    /// The class for how it looks.
    kind: &'static str,
    symbol: &'static str,
    word: &'static str,
}

impl News {
    const NOTHING: Self = Self { kind: "nothing", symbol: "", word: "" };

    fn of(app: &App) -> Self {
        let done = |word| Self { kind: "done", symbol: "check", word };
        if let Some(job) = &*app.job.borrow() {
            let name = Name::of(&job.task);
            return match &*job.end.borrow() {
                Some(_) => done(name.done),
                None => Self { kind: "running", symbol: name.symbol, word: name.running },
            };
        }
        if let Some(finished) = &*app.finished.borrow() {
            return Self { kind: "failed", symbol: "alert", word: Name::of(&finished.task).failed };
        }
        if let Some(landing) = &*app.landing.borrow() {
            return done(landing.ending.word());
        }
        if app.data.borrow().prepared.is_some() {
            return done("Ready to switch");
        }
        match app.done.get() {
            Some((word, since)) if since.elapsed() < LINGERS => done(word),
            // The page is open although there is nothing to see on it.
            _ if app.page.get() == Page::Activity => {
                Self { kind: "nothing", symbol: Page::Activity.symbol(), word: Page::Activity.name() }
            }
            _ => Self::NOTHING,
        }
    }
}

/// What is behind the word, for somebody who points at it.
fn hint(app: &App) -> Option<String> {
    if let Some(job) = &*app.job.borrow() {
        let now = job.end.borrow().clone().unwrap_or_else(|| activity::sentence(&job.live.lock()));
        return Some(format!("{}\n{now}", job.title));
    }
    if let Some(finished) = &*app.finished.borrow() {
        return Some(format!("{}\n{}", finished.problem.title, words::moment(finished.time)));
    }
    let is_waiting = app.data.borrow().prepared.is_some();
    is_waiting.then(|| "The new system is built and waits for you".into())
}

pub struct Spot {
    pub widget: gtk::ToggleButton,
    symbol: Slot<&'static str>,
    words: gtk::Box,
    word: gtk::Label,
    dots: gtk::Box,
    /// The dots where there is no room for words.
    below: gtk::Box,
    is_small: Cell<bool>,
}

impl Spot {
    pub fn new(app: &Rc<App>) -> Self {
        let content = line(12.0);
        let (symbol, word, dots) = (Slot::new(), label("", &[]), dots());
        symbol.place.set_valign(gtk::Align::Center);
        let words = line(0.0);
        words.add_css_class("wide");
        words.append(&word);
        words.append(&dots);
        content.append(&symbol.place);
        content.append(&words);
        let below = self::dots();
        below.set_halign(gtk::Align::Center);
        below.set_valign(gtk::Align::End);
        let whole = gtk::Overlay::builder().child(&content).build();
        whole.add_overlay(&below);
        let widget =
            gtk::ToggleButton::builder().child(&whole).css_classes(["nav", "spot"]).name("job").build();
        widget.set_has_tooltip(true);
        let asking = Rc::clone(app);
        widget.connect_query_tooltip(move |_, _, _, _, tooltip| {
            let hint = hint(&asking);
            tooltip.set_text(hint.as_deref());
            hint.is_some()
        });
        let going = Rc::clone(app);
        widget.connect_clicked(move |_| going.go(Page::Activity));
        Self { widget, symbol, words, word, dots, below, is_small: Cell::new(false) }
    }

    pub fn set_small(&self, is_small: bool) {
        self.is_small.set(is_small);
        self.words.set_visible(!is_small);
    }

    /// Brings it in line. This runs many times in a second while something is going on.
    pub fn update(&self, app: &App) {
        let News { kind, symbol, word } = News::of(app);
        for class in ["nothing", "running", "done", "failed"] {
            set_class(&self.widget, class, class == kind);
        }
        self.widget.set_active(app.page.get() == Page::Activity);
        let has_something = !word.is_empty();
        self.widget.set_can_target(has_something);
        self.widget.set_focusable(has_something);
        let runs = kind == "running";
        self.dots.set_visible(runs);
        self.below.set_visible(runs && self.is_small.get());
        self.symbol.place.set_visible(has_something);
        self.symbol.show(symbol, |place, symbol| {
            if !symbol.is_empty() {
                place.append(&icon(symbol));
            }
        });
        if set_text(&self.word, word) {
            self.widget.update_property(&[gtk::accessible::Property::Label(word)]);
        }
    }
}

/// Three dots after a word that light up one after another. They always take the same room, and stand still while nobody
/// can see them.
fn dots() -> gtk::Box {
    let dots = line(0.0);
    for _ in 0..3 {
        dots.append(&label(".", &[]));
    }
    let timer: Rc<Cell<Option<glib::SourceId>>> = Rc::default();
    let running = Rc::clone(&timer);
    dots.connect_map(move |dots| {
        if !look().animations {
            return;
        }
        let (dots, lit) = (dots.downgrade(), Cell::new(0));
        let blink = move || {
            let Some(dots) = dots.upgrade() else { return glib::ControlFlow::Break };
            lit.set(lit.get() % 3 + 1);
            let all = std::iter::successors(dots.first_child(), WidgetExt::next_sibling);
            for (at, dot) in all.enumerate() {
                dot.set_opacity(if at < lit.get() { 1.0 } else { FAINT });
            }
            glib::ControlFlow::Continue
        };
        running.set(Some(glib::timeout_add_local(BLINK, blink)));
    });
    dots.connect_unmap(move |_| {
        if let Some(timer) = timer.take() {
            timer.remove();
        }
    });
    dots
}

impl App {
    /// Says for a while that this worked.
    pub(super) fn show_done(self: &Rc<Self>, task: &Task) {
        self.done.set(Some((Name::of(task).done, Instant::now())));
        let app = Rc::downgrade(self);
        glib::timeout_add_local_once(LINGERS, move || {
            if let Some(app) = app.upgrade() {
                app.update_spot();
            }
        });
    }

    /// Brings every place for the job in line. In the side panel, a job that runs takes the whole bar.
    pub(super) fn update_spot(self: &Rc<Self>) {
        if let Some(view) = &*self.view.borrow() {
            view.sidebar.update(self);
            view.spot.update(self);
            let is_panel = view.form == WindowMode::Panel;
            let is_wanted = matches!(News::of(self).kind, "done" | "failed");
            view.spot.widget.set_visible(is_panel && is_wanted && self.page.get() != Page::Activity);
        }
    }
}

/// The job in the bar at the bottom, for a window without a sidebar.
pub fn in_bar(app: &Rc<App>, job: &Job) -> Bar {
    let (showing, stopping) = (Rc::clone(app), Rc::clone(app));
    let state = job.live.lock();
    Bar::new(&job.title, activity::sentence(&state))
        .part(state.progress())
        .action(Action::new("", "Show", move || showing.go(Page::Activity)))
        .action(
            Action::new("stop", "Stop", move || stopping.stop())
                .ready(!job.cancel.is_cancelled() && !state.is_critical),
        )
}
