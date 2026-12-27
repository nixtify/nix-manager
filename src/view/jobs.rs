//! What somebody can ask for. Each order is one job, from its name to what is said about it afterwards.

use std::collections::BTreeMap;

use anyhow::Result;

use super::{data::Data, words};
use crate::{
    config::{Settings, channel_address},
    engine::{
        changed::Changed,
        explain::{Again, Problem},
        generations,
        history::{End, Subject, Task},
        lists::Lists,
        live::Live,
        prepare::{self, Order, Prepared},
        profiles, pull,
        recorder::Ending,
        root::{self, Done},
        storage,
        without::Detour,
    },
    util::{Cancel, Cancelled},
};

/// The names of the steps, each with its symbol.
pub type Steps = [(&'static str, &'static str)];

type Work = dyn FnOnce(&Live, &Cancel, &dyn Fn()) -> Result<Outcome> + Send;

/// Something that can be done now.
pub struct Job {
    pub subject: Subject,
    pub steps: &'static Steps,
    /// The system asks for the password before it begins.
    pub needs_password: bool,
    work: Box<Work>,
}

/// What came out of it.
pub enum Outcome {
    /// A new system waits.
    Prepared(Box<Prepared>),
    /// Another system is in use, or will be after the next start.
    Switched { done: Done, now: bool },
    /// So much is free again.
    Freed(u64),
    /// There is nothing more to it than this.
    Said(String),
}

impl Job {
    /// Nothing if it does not make sense any more.
    pub fn of(task: Task, data: &Data, settings: &Settings) -> Option<Self> {
        match &task {
            Task::Prepare { .. } => Self::prepare(task, data),
            Task::Activate { system, now } => {
                let prepared = data.prepared.clone().filter(|prepared| prepared.system == *system);
                match prepared {
                    Some(prepared) => Some(Self::activate(prepared, *now)),
                    // One that did not take over completely is a generation already and does not wait any more.
                    None => {
                        let generation = data.generations.iter().find(|one| one.path == *system)?;
                        Some(Self::go_to(generation.number, *now))
                    }
                }
            }
            Task::GoTo { number, now } => Some(Self::go_to(*number, *now)),
            Task::Delete { numbers } => Some(Self::delete(numbers.clone())),
            Task::CleanUp => {
                let expected = data.usage.free;
                let work = move |live: &Live, cancel: &Cancel, _: &dyn Fn()| {
                    storage::collect(expected, live, cancel).map(Outcome::Freed)
                };
                Some(Self::new("Cleaning up", task, &storage::CLEAN_STEPS, work))
            }
            Task::Pull => Self::pull(data),
            Task::AddProgram { attribute, allows_unfree } => {
                let source = settings.programs.address();
                let source = source.unwrap_or_else(|| channel_address(&data.channel(None)));
                let (title, wanted, is_agreed) =
                    (format!("Installing {attribute}"), attribute.clone(), *allows_unfree);
                Some(Self::new(title, task, &profiles::STEPS, move |live, cancel, _| {
                    profiles::add(&source, &wanted, is_agreed, live, cancel)?;
                    Ok(Outcome::Said(format!("{wanted} is installed")))
                }))
            }
            Task::RemoveProgram { name } => {
                let (title, name) = (format!("Removing {name}"), name.clone());
                Some(Self::new(title, task, &profiles::STEPS, move |live, cancel, _| {
                    profiles::remove(&name, live, cancel)?;
                    Ok(Outcome::Said(format!("{name} is gone")))
                }))
            }
            Task::UpdatePrograms { names } => {
                let title = format!("Updating {}", words::count(names.len(), "program"));
                let names = names.clone();
                Some(Self::new(title, task, &profiles::STEPS, move |live, cancel, _| {
                    let updated = profiles::upgrade(&names, live, cancel)?;
                    Ok(Outcome::Said(profiles::outcome(&names, &updated)))
                }))
            }
            _ => None,
        }
    }

    fn new(
        title: impl Into<String>,
        task: Task,
        steps: &'static Steps,
        work: impl FnOnce(&Live, &Cancel, &dyn Fn()) -> Result<Outcome> + Send + 'static,
    ) -> Self {
        Self { subject: Subject::new(title, task), steps, needs_password: false, work: Box::new(work) }
    }

    fn with_password(self) -> Self {
        Self { needs_password: true, ..self }
    }

    /// Builds a new system with these changes and those of one that still waits. The running one stays until somebody
    /// switches.
    fn prepare(task: Task, data: &Data) -> Option<Self> {
        let Task::Prepare { updates, switches, programs, despite } = task else { return None };
        let mut order = Order { place: data.place.clone()?, updates, switches, programs };
        if let Some(waiting) = &data.prepared {
            order.include(waiting);
        }
        let title: String = match (order.updates.len(), order.switches.len() + order.programs.len()) {
            (0, 0) => "Building your configuration".into(),
            (0, count) => format!("Applying {}", words::count(count, "change")),
            (count, _) => format!("Updating {}", words::count(count, "source")),
        };
        let before = |name: &str| data.inputs.iter().find(|input| input.name == name);
        let before = |name: &str| before(name).map_or_else(String::new, |input| input.revision.clone());
        let sources = order.updates.iter();
        let sources =
            sources.map(|(name, revision)| (name.clone(), before(name), revision.clone())).collect();
        let task = Task::Prepare {
            updates: order.updates.clone(),
            switches: order.switches.clone(),
            programs: order.programs.clone(),
            despite: despite.clone(),
        };
        let job = Self::new(title, task, &prepare::STEPS, move |live, cancel, _| {
            let ask = |question: &crate::engine::ahead::Question| despite.contains(&question.doubt);
            Ok(Outcome::Prepared(Box::new(prepare::prepare(&order, &ask, live, cancel)?)))
        });
        Some(Self { subject: Subject { sources, ..job.subject }, ..job })
    }

    /// Lets the system that was built take over.
    fn activate(prepared: Prepared, now: bool) -> Self {
        let title = if now { "Switching to the new system" } else { "Preparing the next start" };
        let task = Task::Activate { system: prepared.system.clone(), now };
        let sources = prepared.sources();
        let job = Self::new(title, task, &prepare::SWITCH_STEPS, move |live, cancel, ready| {
            Ok(Outcome::Switched { done: prepared.activate(now, live, cancel, ready)?, now })
        });
        Self { subject: Subject { sources, ..job.subject }, ..job }.with_password()
    }

    /// Goes to another generation.
    fn go_to(number: u32, now: bool) -> Self {
        let (title, task) = (format!("Going to generation {number}"), Task::GoTo { number, now });
        let work = move |live: &Live, cancel: &Cancel, ready: &dyn Fn()| {
            live.step(prepare::PASSWORD, "Waiting for the password");
            let ready = || {
                live.step(prepare::SWITCH, "Getting ready");
                ready();
            };
            let action = if now { "switch" } else { "boot" };
            let done =
                root::run(&["generation", &number.to_string(), action], live, cancel, ready, || Ok(()))?;
            Ok(Outcome::Switched { done, now })
        };
        Self::new(title, task, &prepare::SWITCH_STEPS, work).with_password()
    }

    fn delete(numbers: Vec<u32>) -> Self {
        let count = words::count(numbers.len(), "generation");
        let task = Task::Delete { numbers: numbers.clone() };
        let work = move |live: &Live, cancel: &Cancel, ready: &dyn Fn()| {
            storage::delete(&numbers, live, cancel, ready)?;
            let count = words::count(numbers.len(), "generation");
            Ok(Outcome::Said(format!("Removed {count}. “Clean up” gives the room back")))
        };
        Self::new(format!("Removing {count}"), task, &storage::REMOVE_STEPS, work).with_password()
    }

    fn pull(data: &Data) -> Option<Self> {
        let place = data.place.clone()?;
        let steps = &[("Get", "download")];
        Some(Self::new("Getting the new commits", Task::Pull, steps, move |live, _, _| {
            live.step("Get", "Getting the new commits");
            let arrived = pull::pull(&place, live)?;
            let commits = words::count(arrived.commits, "commit");
            let versions = if arrived.has_lock { ", with other versions of the sources" } else { "" };
            Ok(Outcome::Said(format!("{commits} arrived{versions}. Build the system to use what is new")))
        }))
    }

    /// Does it. `ready` is called once the password was right.
    pub fn run(self, live: &Live, cancel: &Cancel, ready: &dyn Fn()) -> Result<Outcome> {
        (self.work)(live, cancel, ready)
    }
}

/// The same job for changes that nobody has asked for before.
pub fn preparing(
    updates: BTreeMap<String, String>,
    data: &Data,
    wanted: &crate::engine::draft::Wanted,
) -> Task {
    let programs = data.home.lists().map(|lists| wanted.changes(lists)).unwrap_or_default();
    Task::Prepare { updates, switches: wanted.switches.clone(), programs, despite: Vec::new() }
}

/// What can be tried after a job that did not work.
#[derive(Clone, Debug, PartialEq)]
pub enum Way {
    /// Without the programs that it stopped at.
    Around(Detour),
    /// Without the source that has a problem.
    Others(Task),
    Anyway(Task),
    Again(Task),
}

/// All of them, the best one first. Nothing makes sense for a job that nobody knows.
pub fn ways(task: &Task, problem: &Problem, lists: Option<&Lists>) -> Vec<Way> {
    if *task == Task::Unknown {
        return Vec::new();
    }
    let around = lists.and_then(|lists| Detour::of(problem, task, lists)).map(Way::Around);
    let again = Way::Again(task.clone());
    let others = problem.source.as_ref().and_then(|source| task.without(source)).map(Way::Others);
    let anyway = match problem.again {
        Again::Despite(doubt) => task.despite(doubt).map(Way::Anyway),
        Again::AfterChange | Again::Helps => None,
    };
    let rest = if problem.again == Again::AfterChange && around.is_none() {
        [others, Some(again), None]
    } else {
        [Some(again), anyway, others]
    };
    around.into_iter().chain(rest.into_iter().flatten()).collect()
}

impl Way {
    pub fn text(&self) -> String {
        match self {
            Self::Around(detour) => detour.text(),
            Self::Others(_) => "Update the others".into(),
            Self::Anyway(_) => "Go on anyway".into(),
            Self::Again(_) => "Try again".into(),
        }
    }
}

impl Outcome {
    /// What to say about it, and whether that is bad.
    pub fn words(&self) -> (String, bool) {
        match self {
            Self::Prepared(prepared) if prepared.is_same => ("Nothing changes".into(), false),
            Self::Prepared(_) => ("The new system is ready".into(), false),
            Self::Switched { done, .. } if !done.failed.is_empty() => {
                (format!("Switched, but this did not start: {}", done.failed.join(", ")), true)
            }
            Self::Switched { now: false, .. } => ("Done. The next start brings the new system".into(), false),
            Self::Switched { done, .. }
                if done.needs_restart || generations::needs_restart(generations::RUNNING) =>
            {
                ("Done. A restart brings the last part".into(), false)
            }
            Self::Switched { .. } => ("Your new system is running".into(), false),
            Self::Freed(0) => ("There was nothing to clean up".into(), false),
            Self::Freed(bytes) => (format!("Freed {}", words::size(*bytes)), false),
            Self::Said(text) => (text.clone(), false),
        }
    }
}

/// How a job ended, for its record. `text` is what to say if it worked, and whether that is bad. `cut_off` tells that the
/// computer or the program had to stop, which nobody asked for.
pub fn ending(
    result: Result<(String, bool)>,
    live: &Live,
    changed: Changed,
    cut_off: impl FnOnce(Changed) -> Option<Problem>,
) -> Ending {
    let failed = |end: End, problem: Problem| Ending {
        end,
        text: problem.title.clone(),
        is_bad: true,
        problem: Some(problem),
        changed,
        is_seen: false,
    };
    match result {
        Ok((text, is_bad)) => {
            Ending { end: End::Worked, text, is_bad, problem: None, changed, is_seen: true }
        }
        Err(error) if !error.is::<Cancelled>() => failed(End::Failed, Problem::of(&error)),
        Err(_) => match cut_off(changed) {
            Some(problem) => failed(End::CutOff, problem),
            None => Ending {
                end: End::Stopped,
                text: match live.lock().received {
                    // Cleaning up goes on piece by piece.
                    freed @ 1.. if changed == Changed::Store => {
                        format!("Stopped. {} are free already", words::size(freed))
                    }
                    _ => format!("Stopped. {}", changed.sentence().trim_end_matches('.')),
                },
                is_bad: changed == Changed::Unknown,
                problem: None,
                changed,
                is_seen: true,
            },
        },
    }
}
