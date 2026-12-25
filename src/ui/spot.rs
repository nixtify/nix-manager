//! The place for the job. It is always there and has the same size, whether something is going on or not, so nothing
//! has to make room when a job starts.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gtk::{Align, prelude::*};

use super::{
    App, activity,
    bar::{Action, Bar},
    drawings::Ring,
    jobs::Job,
    page::Page,
    widgets::{column, icon, label, line, set_class, set_text},
    words,
};
use crate::{
    config::WindowMode,
    engine::{
        history::Task,
        live::{ItemKind, ItemState, State, StepState},
        prepare, storage,
    },
};

/// Words that change more often than this cannot be read.
const CALM: Duration = Duration::from_secs(1);

/// The one thing that matters most about jobs right now.
enum News {
    Nothing,
    Running {
        title: String,
        now: &'static str,
        /// `None` for a job that cannot say how far it is.
        part: Option<f64>,
        /// The same in whole sentences, for somebody who points at it.
        hint: String,
    },
    /// A new system is built and needs an answer.
    Waiting,
    Failed {
        title: &'static str,
        when: String,
    },
}

pub struct Spot {
    pub widget: gtk::Button,
    words: gtk::Box,
    title: gtk::Label,
    detail: gtk::Label,
    bar: gtk::ProgressBar,
    signs: [(gtk::DrawingArea, &'static str); 2],
    ring: Ring,
    /// Without room for words, there is only a sign.
    is_small: Cell<bool>,
    said: Cell<Option<Instant>>,
}

impl News {
    fn of(app: &App) -> Self {
        if let Some(job) = &*app.job.borrow() {
            let state = job.live.lock();
            let is_known = state.step_fraction().is_some() || state.steps.len() > 1;
            return Self::Running {
                title: short(&job.task),
                now: doing(&state),
                part: is_known.then(|| state.progress()),
                hint: format!("{}\n{}", job.title, activity::sentence(&state)),
            };
        }
        if let Some(finished) = &*app.finished.borrow() {
            return Self::Failed { title: failure(&finished.task), when: words::moment(finished.time) };
        }
        if app.data.borrow().prepared.is_some() { Self::Waiting } else { Self::Nothing }
    }

    /// The class for how it looks.
    fn class(&self) -> &'static str {
        match self {
            Self::Nothing => "nothing",
            Self::Running { .. } => "running",
            Self::Waiting => "waiting",
            Self::Failed { .. } => "failed",
        }
    }
}

/// What a job does, in two words. There are about eighteen letters of room beside a sidebar at its usual width.
fn short(task: &Task) -> String {
    let last = |attribute: &str| attribute.rsplit('.').next().unwrap_or_default().to_string();
    match task {
        Task::Prepare { updates, switches, programs } => {
            match (updates.len(), switches.len() + programs.len()) {
                (0, 0) => "Rebuild".into(),
                (0, count) => format!("Apply {}", words::count(count, "change")),
                (count, _) => format!("Update {}", words::count(count, "source")),
            }
        }
        Task::Activate { now: true, .. } => "Switch".into(),
        Task::Activate { now: false, .. } => "Next start".into(),
        Task::GoTo { number, .. } => format!("Generation {number}"),
        Task::Delete { numbers } => format!("Remove {}", numbers.len()),
        Task::CleanUp => "Clean up".into(),
        Task::Optimise => "Optimise".into(),
        Task::Pull => "Get commits".into(),
        Task::AddProgram { attribute, .. } => format!("Install {}", last(attribute)),
        Task::RemoveProgram { name } => format!("Remove {}", last(name)),
        Task::UpdatePrograms { names } => match names.as_slice() {
            [name] => format!("Update {}", last(name)),
            names => format!("Update {}", words::count(names.len(), "program")),
        },
        Task::RestorePrograms { number } => format!("Version {number}"),
        Task::SetSplash { .. } => "Boot splash".into(),
        Task::Dots(_) => "Dots".into(),
        Task::Unknown => "Job".into(),
    }
}

/// "19 %  Working out"
fn line_of(now: &str, part: Option<f64>) -> String {
    part.map_or(now.into(), |part| format!("{} %  {now}", (part * 100.0).floor()))
}

/// The step that runs, in one word. The numbers beside it need the rest of the room.
fn doing(state: &State) -> &'static str {
    let is_active =
        |kind: ItemKind| state.items.iter().any(|item| item.kind == kind && item.state == ItemState::Active);
    let step = state.steps.iter().find(|step| step.state == StepState::Active);
    match step.map(|step| step.name.as_ref()) {
        Some(prepare::LOOK_UP) => "Looking up",
        Some(prepare::WORK_OUT) => "Working out",
        Some(prepare::BUILD) if is_active(ItemKind::Build) => "Building",
        Some(prepare::BUILD) => "Downloading",
        Some(prepare::COMPARE) => "Comparing",
        Some(prepare::PASSWORD) => "Password",
        Some(prepare::SWITCH) => "Switching",
        Some(storage::REMOVE) => "Removing",
        Some("Look around") => "Looking",
        Some("Delete") => "Deleting",
        Some("Link the same files") => "Linking",
        Some("Get") => "Downloading",
        Some(_) => "Working",
        None => "Finishing",
    }
}

/// What did not work, in two words.
fn failure(task: &Task) -> &'static str {
    match task {
        Task::Prepare { updates, .. } if updates.is_empty() => "Build failed",
        Task::Prepare { .. } | Task::UpdatePrograms { .. } => "Update failed",
        Task::Activate { .. } | Task::GoTo { .. } => "Switch failed",
        Task::Delete { .. } | Task::RemoveProgram { .. } => "Removal failed",
        Task::CleanUp => "Clean up failed",
        Task::Pull => "Pull failed",
        Task::AddProgram { .. } => "Install failed",
        Task::Dots(_) => "Dots failed",
        Task::Optimise | Task::RestorePrograms { .. } | Task::SetSplash { .. } | Task::Unknown => {
            "Job failed"
        }
    }
}

impl Spot {
    pub fn new(app: &Rc<App>) -> Self {
        let words = column(4.0);
        let (title, detail) = (label("", &[]), label("", &["caption", "version"]));
        for text in [&title, &detail] {
            // The place is as wide as the sidebar, however long they are.
            text.set_max_width_chars(1);
            text.set_hexpand(true);
        }
        let signs = [("failed", "alert"), ("waiting", "flake")].map(|(class, symbol)| (icon(symbol), class));
        let ring = Ring::new();
        let bar = gtk::ProgressBar::builder().css_classes(["thin"]).build();
        for part in [title.upcast_ref::<gtk::Widget>(), detail.upcast_ref(), bar.upcast_ref()] {
            words.append(part);
        }
        words.set_hexpand(true);
        words.set_valign(Align::Center);
        let content = line(10.0);
        content.append(&ring.area);
        for (sign, _) in &signs {
            content.append(sign);
        }
        content.append(&words);
        let widget = gtk::Button::builder().child(&content).css_classes(["spot"]).build();
        let app = Rc::clone(app);
        widget.connect_clicked(move |_| app.go(Page::Activity));
        let spot = Self {
            widget,
            words,
            title,
            detail,
            bar,
            signs,
            ring,
            is_small: Cell::new(false),
            said: Cell::default(),
        };
        spot.set_small(false);
        spot
    }

    pub fn set_small(&self, is_small: bool) {
        self.is_small.set(is_small);
        self.words.set_visible(!is_small);
        set_class(&self.widget, "small", is_small);
        if let Some(content) = self.widget.child() {
            content.set_halign(if is_small { Align::Center } else { Align::Fill });
        }
    }

    /// Brings it in line. This runs many times in a second while something is going on.
    pub fn update(&self, app: &App) {
        let news = News::of(app);
        for class in ["nothing", "running", "waiting", "failed"] {
            set_class(&self.widget, class, class == news.class());
        }
        set_class(&self.widget, "here", app.page.get() == Page::Activity);
        let has_something = !matches!(news, News::Nothing);
        self.widget.set_can_target(has_something);
        self.widget.set_focusable(has_something);
        for (sign, class) in &self.signs {
            sign.set_visible(*class == news.class());
        }
        self.ring.area.set_visible(self.is_small.get() && matches!(news, News::Running { .. }));
        self.bar.set_visible(matches!(news, News::Running { .. }));
        let (title, detail, hint) = match news {
            News::Nothing => (String::new(), String::new(), String::new()),
            News::Waiting => {
                ("New system".into(), "Ready to switch".into(), "The new system is built".into())
            }
            News::Failed { title, when } => (title.into(), when, "Shows what went wrong".into()),
            News::Running { title, now, part, hint } => {
                match part {
                    // GTK draws an empty bar much too high.
                    Some(part) => self.bar.set_fraction(part.max(0.01)),
                    None => self.bar.pulse(),
                }
                self.ring.show(part.unwrap_or(0.25));
                let is_new = self.title.text() != title;
                if !is_new && self.said.get().is_some_and(|said| said.elapsed() < CALM) {
                    return;
                }
                self.said.set(Some(Instant::now()));
                (title, line_of(now, part), hint)
            }
        };
        if set_text(&self.title, &title) | set_text(&self.detail, &detail) {
            self.widget.set_tooltip_text(Some(&hint));
            let words = [title, detail].join(", ");
            self.widget.update_property(&[gtk::accessible::Property::Label(&words)]);
        }
    }
}

impl App {
    /// Brings every place for the job in line. In the side panel, a job that runs takes the whole bar.
    pub(super) fn update_spot(self: &Rc<Self>) {
        if let Some(view) = &*self.view.borrow() {
            view.sidebar.update(self);
            view.spot.update(self);
            let is_panel = view.form == WindowMode::Panel;
            let is_wanted = matches!(News::of(self), News::Waiting | News::Failed { .. });
            view.spot.widget.set_visible(is_panel && is_wanted && self.page.get() != Page::Activity);
        }
    }
}

/// The job in the bar at the bottom, for a window without a sidebar.
pub fn in_bar(app: &Rc<App>, job: &Job) -> Bar {
    let (showing, stopping) = (Rc::clone(app), Rc::clone(app));
    let state = job.live.lock();
    let detail = format!("{:.0} %, {}", (state.progress() * 100.0).floor(), activity::sentence(&state));
    Bar::new(&job.title, detail)
        .part(state.progress())
        .action(Action::new("", "Show", move || showing.go(Page::Activity)))
        .action(
            Action::new("stop", "Stop", move || stopping.stop())
                .ready(!job.cancel.is_cancelled() && !state.is_critical),
        )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::engine::live::Live;

    /// Letters that fit beside the usual sidebar, in the widest font that people use there.
    const ROOM: (usize, usize) = (18, 19);

    #[test]
    fn a_job_is_named_in_a_few_letters() {
        let update = |count: usize| Task::Prepare {
            updates: (0..count).map(|at| (at.to_string(), String::new())).collect(),
            switches: BTreeMap::new(),
            programs: Vec::new(),
        };
        assert_eq!((short(&update(0)), short(&update(1))), ("Rebuild".into(), "Update 1 source".into()));
        let names = |count: usize| (0..count).map(|at| at.to_string()).collect();
        let tasks = [
            update(12),
            Task::Delete { numbers: (0..100).collect() },
            Task::GoTo { number: 1234, now: true },
            Task::UpdatePrograms { names: names(12) },
            Task::AddProgram { attribute: "kdePackages.dolphin".into(), allows_unfree: false },
        ];
        for task in tasks {
            let name = short(&task);
            assert!(name.chars().count() <= ROOM.0, "{name} is too long");
        }
    }

    #[test]
    fn every_step_has_a_word() {
        let all =
            [&prepare::STEPS[..], &prepare::SWITCH_STEPS, &storage::CLEAN_STEPS, &storage::REMOVE_STEPS];
        for steps in all.into_iter().chain([&storage::OPTIMISE_STEPS[..]]) {
            for (name, _) in steps {
                let live = Live::new(steps);
                live.step(name, "");
                let word = doing(&live.lock());
                assert_ne!(word, "Working", "{name} has no word of its own");
                assert!(line_of(word, Some(1.0)).chars().count() <= ROOM.1, "{word} is too long");
            }
        }
    }
}
