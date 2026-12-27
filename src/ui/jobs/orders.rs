//! What somebody can ask for. Each order starts one job.

use std::{collections::BTreeMap, rc::Rc};

use super::super::{App, activity::landing::Landing, messages::Notice, page::Page, widgets::background};
use crate::{
    engine::{
        check, explain::Problem, history::Task, known, prepare::Prepared, switches::Values, without::Detour,
    },
    view::jobs::{self, Outcome, Takeover},
};

impl App {
    /// Starts what somebody asked for, also once more.
    pub(in crate::ui) fn order(self: &Rc<Self>, task: Task) {
        match task {
            Task::Dots(order) => return self.obey(order),
            Task::SignIn => return self.sign_in(),
            _ => {}
        }
        let job = jobs::Job::of(task, &self.data.borrow(), &self.settings.borrow());
        let job = match job {
            Ok(job) => job,
            Err(why) => return self.tell(why, true),
        };
        // It can have become another one, such as going to a generation that is this system.
        let task = job.subject.task.clone();
        let is_large = matches!(
            task,
            Task::Prepare { .. } | Task::Activate { .. } | Task::GoTo { .. } | Task::CleanUp | Task::Optimise
        );
        let (subject, steps) = (job.subject.clone(), job.steps);
        let then = move |app: &Rc<Self>, outcome| app.arrive(&task, outcome);
        if job.needs_password {
            let work = |live: &_, cancel: &_, ready: &dyn Fn()| job.run(live, cancel, ready);
            self.with_password(subject, steps, is_large, work, then);
        } else {
            self.start(subject, steps, is_large, |live, cancel| job.run(live, cancel, &|| ()), then);
        }
    }

    /// Updates these sources. The running system stays until somebody switches.
    pub(in crate::ui) fn update(self: &Rc<Self>, updates: BTreeMap<String, String>) {
        let (switches, programs, despite) = (Values::new(), Vec::new(), Vec::new());
        self.order(Task::Prepare { updates, switches, programs, despite });
    }

    /// Does the same job without the programs that it stopped at, and keeps in mind that nobody wants them right now.
    pub(in crate::ui) fn go_around(self: &Rc<Self>, detour: Detour) {
        self.want_for_job(|wanted| {
            if let Some(lists) = self.data.borrow().home.lists() {
                detour.choose(wanted, lists);
            }
        });
        self.order(detour.task);
    }

    /// Puts in place what came out of a job, and says it.
    fn arrive(self: &Rc<Self>, task: &Task, outcome: Outcome) -> Notice {
        let (text, bad) = outcome.words();
        match outcome {
            Outcome::Prepared(prepared) => {
                let mut data = self.data.borrow_mut();
                (data.prepared, data.is_current) = (Some(*prepared), true);
            }
            Outcome::Switched { takeover, failed } => self.land(takeover, failed),
            Outcome::Freed(_) | Outcome::Said(_) => {}
        }
        match task {
            Task::Activate { .. } => self.data.borrow_mut().prepared = None,
            Task::Delete { .. } => self.choices.borrow_mut().marked.clear(),
            Task::CleanUp => self.data.borrow_mut().usage.clean(),
            Task::Pull => _ = self.preview.replace(None),
            _ => {}
        }
        if matches!(task, Task::Activate { .. } | Task::Delete { .. } | Task::Optimise) {
            self.weigh_again();
        }
        Notice { text, bad }
    }

    /// The page of the job says how the switch ended, or a message if nobody looks at the page.
    fn land(&self, takeover: Takeover, failed: Vec<String>) {
        let live = self.job.borrow().as_ref().map(|job| job.live.clone());
        let time = check::now();
        self.landing.replace(live.map(|live| Landing { live, time, takeover, failed }));
    }

    pub(in crate::ui) fn discard(self: &Rc<Self>) {
        let Some(prepared) = self.data.borrow_mut().prepared.take() else { return };
        self.put_away();
        let app = Rc::clone(self);
        background(
            move || prepared.discard(),
            move |result| {
                match result {
                    Ok(others) if others.is_empty() => {
                        app.tell("Discarded. Your system stays as it is", false);
                    }
                    Ok(others) => {
                        let names = known::names(&others);
                        app.tell(
                            format!("Discarded, but {names} has other changes and stays as it is"),
                            true,
                        );
                    }
                    Err(error) => app.tell(format!("{error:#}"), true),
                }
                app.load(false);
            },
        );
        if self.page.get() == Page::Activity {
            self.go(Page::Updates);
        }
    }

    /// A build that changed nothing at all is only news once. Nobody has to say that it can go.
    pub(in crate::ui) fn forget_nothing(self: &Rc<Self>) {
        let is_nothing = |prepared: &mut Prepared| !prepared.is_worth_keeping();
        let nothing = self.data.borrow_mut().prepared.take_if(is_nothing);
        if let Some(nothing) = nothing {
            nothing.forget();
        }
    }

    /// A build that turned out to be the same system only has to be written down.
    pub(in crate::ui) fn keep(self: &Rc<Self>) {
        let Some(prepared) = self.data.borrow_mut().prepared.take() else { return };
        self.put_away();
        let app = Rc::clone(self);
        let text =
            if prepared.updated.is_empty() { "Nothing had to change" } else { "The new sources are kept" };
        background(
            move || prepared.keep(),
            move |result| {
                match result {
                    Ok(()) => app.tell(text, false),
                    Err(error) => {
                        let problem = Problem::of(&error);
                        app.tell(format!("{problem}. {}", problem.text()), true);
                    }
                }
                app.load(false);
            },
        );
        self.go(Page::Overview);
    }

    pub(in crate::ui) fn restart(self: &Rc<Self>) {
        let app = Rc::clone(self);
        background(
            || {
                let mut command = std::process::Command::new("systemctl");
                command.arg("reboot");
                crate::engine::run::read(command)
            },
            move |result| {
                if let Err(error) = result {
                    app.tell(format!("Cannot restart: {error}"), true);
                }
            },
        );
    }
}
