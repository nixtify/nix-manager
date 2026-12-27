//! What somebody can ask for. Each order starts one job.

use std::{collections::BTreeMap, rc::Rc};

use super::super::{
    App,
    activity::landing::{Ending as Landed, Landing},
    messages::Notice,
    page::Page,
    widgets::background,
    words,
};
use crate::config::channel_address;
use crate::engine::{
    ahead::Doubt,
    check::now,
    explain::Problem,
    generations,
    history::{Subject, Task},
    known,
    lists::Change,
    prepare::{self, Order, Prepared},
    profiles, pull,
    root::{self, Done},
    storage,
    switches::Values,
    without::Detour,
};

impl App {
    /// Does once more what a job was for.
    pub(in crate::ui) fn again(self: &Rc<Self>, task: Task) {
        match task {
            Task::Prepare { updates, switches, programs, despite } => {
                self.prepare_despite(updates, switches, programs, despite);
            }
            Task::Activate { system, now } => self.activate_again(&system, now),
            Task::GoTo { number, now } => self.go_to(number, now),
            Task::Delete { numbers } => self.delete(numbers),
            Task::CleanUp => self.clean_up(),
            Task::Optimise => self.optimise(),
            Task::Pull => self.pull(),
            Task::AddProgram { attribute, allows_unfree } => self.add_program(&attribute, allows_unfree),
            Task::RemoveProgram { name } => self.remove_program(&name),
            Task::UpdatePrograms { names } => self.update_programs(names),
            Task::RestorePrograms { number } => self.restore_programs(number),
            Task::SetSplash { name } => self.set_splash(&name),
            Task::Dots(order) => self.obey(order),
            Task::SignIn => self.sign_in(),
            Task::Unknown => {}
        }
    }

    /// Does the same job without the programs that it stopped at, and keeps in mind that nobody wants them right now.
    pub(in crate::ui) fn go_around(self: &Rc<Self>, detour: Detour) {
        self.want_for_job(|wanted| {
            if let Some(lists) = self.data.borrow().home.lists() {
                detour.choose(wanted, lists);
            }
        });
        self.again(detour.task);
    }

    /// A system that did not take over completely is a generation already and does not wait any more.
    fn activate_again(self: &Rc<Self>, system: &str, now: bool) {
        let (prepared, number) = {
            let data = self.data.borrow();
            let generation = data.generations.iter().find(|one| one.path == system);
            let prepared = data.prepared.clone().filter(|prepared| prepared.system == system);
            (prepared, generation.map(|one| one.number))
        };
        match (prepared, number) {
            (Some(prepared), _) => self.activate(prepared, now),
            (None, Some(number)) => self.go_to(number, now),
            (None, None) => self.tell("This system is not there any more. Build it again", true),
        }
    }

    /// Builds a new system with these changes and those of one that still waits. The running one stays until somebody
    /// switches.
    pub(in crate::ui) fn prepare(
        self: &Rc<Self>,
        updates: BTreeMap<String, String>,
        switches: Values,
        programs: Vec<Change>,
    ) {
        self.prepare_despite(updates, switches, programs, Vec::new());
    }

    /// The same, for somebody who has seen what speaks against it and wants it anyway.
    fn prepare_despite(
        self: &Rc<Self>,
        updates: BTreeMap<String, String>,
        switches: Values,
        programs: Vec<Change>,
        despite: Vec<Doubt>,
    ) {
        let Some(place) = self.data.borrow().place.clone() else { return };
        let mut order = Order { place, updates, switches, programs };
        if let Some(waiting) = &self.data.borrow().prepared {
            order.include(waiting);
        }
        let title: String = match (order.updates.len(), order.switches.len() + order.programs.len()) {
            (0, 0) => "Building your configuration".into(),
            (0, count) => format!("Applying {}", words::count(count, "change")),
            (count, _) => format!("Updating {}", words::count(count, "source")),
        };
        let sources = {
            let data = self.data.borrow();
            let before = |name: &str| data.inputs.iter().find(|input| input.name == name);
            let before = |name: &str| before(name).map_or_else(String::new, |input| input.revision.clone());
            let sources = order.updates.iter();
            sources.map(|(name, revision)| (name.clone(), before(name), revision.clone())).collect()
        };
        let task = Task::Prepare {
            updates: order.updates.clone(),
            switches: order.switches.clone(),
            programs: order.programs.clone(),
            despite: despite.clone(),
        };
        self.start(
            Subject { title, task, sources },
            &prepare::STEPS,
            true,
            move |live, cancel| {
                prepare::prepare(&order, &|question| despite.contains(&question.doubt), live, cancel)
            },
            move |app, prepared| {
                let text = if prepared.is_same { "Nothing changes" } else { "The new system is ready" };
                let mut data = app.data.borrow_mut();
                (data.prepared, data.is_current) = (Some(prepared), true);
                text.into()
            },
        );
    }

    /// Lets the system that was built take over.
    pub(in crate::ui) fn activate(self: &Rc<Self>, prepared: Prepared, now: bool) {
        let title = if now { "Switching to the new system" } else { "Preparing the next start" };
        let task = Task::Activate { system: prepared.system.clone(), now };
        self.with_password(
            Subject { title: title.into(), task, sources: prepared.sources() },
            &prepare::SWITCH_STEPS,
            true,
            move |live, cancel, ready| prepared.activate(now, live, cancel, ready),
            move |app, done| {
                app.data.borrow_mut().prepared = None;
                app.weigh_again();
                app.land(done, now)
            },
        );
    }

    /// The page of the job says how the switch ended, or a message if nobody looks at the page.
    fn land(&self, done: Done, now: bool) -> Notice {
        let ending = Landed::of(&done, now, generations::needs_restart(generations::RUNNING));
        let text = match ending {
            _ if !done.failed.is_empty() => {
                let text = format!("Switched, but this did not start: {}", done.failed.join(", "));
                return self.landed(ending, done.failed, Notice { text, bad: true });
            }
            Landed::Complete => "Your new system is running",
            Landed::AlmostComplete => "Done. A restart brings the last part",
            Landed::NextStart => "Done. The next start brings the new system",
        };
        self.landed(ending, Vec::new(), text.into())
    }

    fn landed(&self, ending: Landed, failed: Vec<String>, notice: Notice) -> Notice {
        let live = self.job.borrow().as_ref().map(|job| job.live.clone());
        self.landing.replace(live.map(|live| Landing { live, time: now(), ending, failed }));
        notice
    }

    /// Goes to another generation.
    pub(in crate::ui) fn go_to(self: &Rc<Self>, number: u32, now: bool) {
        let action = if now { "switch" } else { "boot" };
        self.with_password(
            Subject::new(format!("Going to generation {number}"), Task::GoTo { number, now }),
            &prepare::SWITCH_STEPS,
            true,
            move |live, cancel, ready| {
                live.step(prepare::PASSWORD, "Waiting for the password");
                let ready = || {
                    live.step(prepare::SWITCH, "Getting ready");
                    ready();
                };
                root::run(&["generation", &number.to_string(), action], live, cancel, ready, || Ok(()))
            },
            move |app, done| app.land(done, now),
        );
    }

    /// Deletes generations, and if wanted also everything that nothing needs any more.
    pub(in crate::ui) fn delete(self: &Rc<Self>, numbers: Vec<u32>) {
        let count = numbers.len();
        let task = Task::Delete { numbers: numbers.clone() };
        self.with_password(
            Subject::new(format!("Removing {}", words::count(count, "generation")), task),
            &storage::REMOVE_STEPS,
            false,
            move |live, cancel, ready| storage::delete(&numbers, live, cancel, ready),
            move |app, ()| {
                app.choices.borrow_mut().marked.clear();
                app.weigh_again();
                let removed = words::count(count, "generation");
                format!("Removed {removed}. “Clean up” on the page Storage gives the room back").into()
            },
        );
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

    pub(in crate::ui) fn clean_up(self: &Rc<Self>) {
        let expected = self.data.borrow().usage.free;
        self.start(
            Subject::new("Cleaning up", Task::CleanUp),
            &storage::CLEAN_STEPS,
            true,
            move |live, cancel| storage::collect(expected, live, cancel),
            |app, freed| {
                app.data.borrow_mut().usage.clean();
                if freed == 0 {
                    "There was nothing to clean up".into()
                } else {
                    format!("Freed {}", words::size(freed)).into()
                }
            },
        );
    }

    pub(in crate::ui) fn optimise(self: &Rc<Self>) {
        self.start(
            Subject::new("Linking files that are the same", Task::Optimise),
            &storage::OPTIMISE_STEPS,
            true,
            storage::optimise,
            |app, freed| {
                app.weigh_again();
                if freed < 1_000_000 {
                    "Every file is already there only once".into()
                } else {
                    format!("Freed {}", words::size(freed)).into()
                }
            },
        );
    }

    pub(in crate::ui) fn pull(self: &Rc<Self>) {
        let Some(place) = self.data.borrow().place.clone() else { return };
        self.start(
            Subject::new("Getting the new commits", Task::Pull),
            &[("Get", "download")],
            false,
            move |live, _| {
                live.step("Get", "Getting the new commits");
                pull::pull(&place, live)
            },
            |app, arrived| {
                app.preview.replace(None);
                let commits = words::count(arrived.commits, "commit");
                let versions = if arrived.has_lock { ", with other versions of the sources" } else { "" };
                format!("{commits} arrived{versions}. Build the system to use what is new").into()
            },
        );
    }

    pub(in crate::ui) fn add_program(self: &Rc<Self>, attribute: &str, allows_unfree: bool) {
        let chosen = self.settings.borrow().programs.address();
        let source = chosen.unwrap_or_else(|| channel_address(&self.channel()));
        let (name, wanted) = (attribute.to_string(), attribute.to_string());
        let task = Task::AddProgram { attribute: attribute.into(), allows_unfree };
        self.start(
            Subject::new(format!("Installing {attribute}"), task),
            &profiles::STEPS,
            false,
            move |live, cancel| profiles::add(&source, &wanted, allows_unfree, live, cancel),
            move |_, ()| format!("{name} is installed").into(),
        );
    }

    pub(in crate::ui) fn remove_program(self: &Rc<Self>, name: &str) {
        let (gone, wanted) = (name.to_string(), name.to_string());
        self.start(
            Subject::new(format!("Removing {name}"), Task::RemoveProgram { name: name.into() }),
            &profiles::STEPS,
            false,
            move |live, cancel| profiles::remove(&wanted, live, cancel),
            move |_, ()| format!("{gone} is gone").into(),
        );
    }

    pub(in crate::ui) fn update_programs(self: &Rc<Self>, names: Vec<String>) {
        let count = names.len();
        let task = Task::UpdatePrograms { names: names.clone() };
        self.start(
            Subject::new(format!("Updating {}", words::count(count, "program")), task),
            &profiles::STEPS,
            false,
            move |live, cancel| {
                let updated = profiles::upgrade(&names, live, cancel)?;
                Ok(profiles::outcome(&names, &updated))
            },
            |_, outcome| outcome.into(),
        );
    }

    pub(in crate::ui) fn restore_programs(self: &Rc<Self>, number: u32) {
        self.start(
            Subject::new(format!("Going back to version {number}"), Task::RestorePrograms { number }),
            &profiles::STEPS,
            false,
            move |live, cancel| profiles::go_back(number, live, cancel),
            move |_, ()| format!("Your programs are as in version {number} again").into(),
        );
    }

    pub(in crate::ui) fn set_splash(self: &Rc<Self>, name: &str) {
        let wanted = name.to_string();
        let text = format!("The next start shows “{name}”");
        self.with_password(
            Subject::new("Changing the boot splash", Task::SetSplash { name: name.into() }),
            &prepare::SWITCH_STEPS,
            false,
            move |live, cancel, ready| {
                live.step(prepare::PASSWORD, "Waiting for the password");
                root::run(&["splash", &wanted], live, cancel, ready, || Ok(()))
            },
            move |_, _| text.into(),
        );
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
