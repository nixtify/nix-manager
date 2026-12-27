//! What somebody can ask for. Each order is one job, from its name to what is said about it afterwards.

use std::collections::BTreeMap;

use anyhow::Result;

use super::{data::Data, words};
use crate::{
    config::{Settings, channel_address},
    engine::{
        ahead::Question,
        changed::Changed,
        draft::Wanted,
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
    /// Another system took over, but these services did not start.
    Switched { takeover: Takeover, failed: Vec<String> },
    /// So much is free again.
    Freed(u64),
    /// There is nothing more to it than this.
    Said(String),
}

/// How far another system took over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Takeover {
    Complete,
    /// It runs, but the kernel or something else that only a restart can replace is still the old one.
    AlmostComplete,
    NextStart,
}

/// Why something cannot begin.
const NOWHERE: &str = "No configuration was found, so there is nothing to build";
const GONE: &str = "This system is not there any more. Build it again";
const NOT_HERE: &str = "This cannot be done again from here";

impl Job {
    /// An error says why it does not make sense any more.
    pub fn of(task: Task, data: &Data, settings: &Settings) -> Result<Self, &'static str> {
        Ok(match task.clone() {
            Task::Prepare { .. } => Self::prepare(task, data).ok_or(NOWHERE)?,
            Task::Activate { system, now } => {
                let prepared = data.prepared.clone().filter(|prepared| prepared.system == system);
                // One that did not take over completely is a generation already and does not wait any more.
                let generation = data.generations.iter().find(|one| one.path == system);
                match (prepared, generation) {
                    (Some(prepared), _) => Self::activate(prepared, now),
                    (None, Some(generation)) => Self::go_to(generation.number, now),
                    (None, None) => return Err(GONE),
                }
            }
            Task::GoTo { number, now } => Self::go_to(number, now),
            Task::Delete { numbers } => Self::delete(numbers),
            Task::CleanUp => {
                let expected = data.usage.free;
                Self::new("Cleaning up", task, &storage::CLEAN_STEPS, move |live, cancel, _| {
                    storage::collect(expected, live, cancel).map(Outcome::Freed)
                })
            }
            Task::Optimise => {
                let title = "Linking files that are the same";
                Self::new(title, task, &storage::OPTIMISE_STEPS, |live, cancel, _| {
                    Ok(match storage::optimise(live, cancel)? {
                        ..1_000_000 => Outcome::Said("Every file is already there only once".into()),
                        freed => Outcome::Freed(freed),
                    })
                })
            }
            Task::Pull => Self::pull(data).ok_or(NOWHERE)?,
            Task::AddProgram { attribute, allows_unfree } => {
                let source = settings.programs.address();
                let source = source.unwrap_or_else(|| channel_address(&data.channel(None)));
                let title = format!("Installing {attribute}");
                Self::of_programs(title, task, move |live, cancel| {
                    profiles::add(&source, &attribute, allows_unfree, live, cancel)?;
                    Ok(format!("{attribute} is installed"))
                })
            }
            Task::RemoveProgram { name } => {
                Self::of_programs(format!("Removing {name}"), task, move |live, cancel| {
                    profiles::remove(&name, live, cancel)?;
                    Ok(format!("{name} is gone"))
                })
            }
            Task::UpdatePrograms { names } => {
                let title = format!("Updating {}", words::count(names.len(), "program"));
                Self::of_programs(title, task, move |live, cancel| {
                    let updated = profiles::upgrade(&names, live, cancel)?;
                    Ok(profiles::outcome(&names, &updated))
                })
            }
            Task::RestorePrograms { number } => {
                Self::of_programs(format!("Going back to version {number}"), task, move |live, cancel| {
                    profiles::go_back(number, live, cancel)?;
                    Ok(format!("Your programs are as in version {number} again"))
                })
            }
            Task::SetSplash { name } => {
                let title = "Changing the boot splash";
                let work = move |live: &Live, cancel: &Cancel, ready: &dyn Fn()| {
                    live.step(prepare::PASSWORD, "Waiting for the password");
                    root::run(&["splash", &name], live, cancel, ready, || Ok(()))?;
                    Ok(Outcome::Said(format!("The next start shows “{name}”")))
                };
                Self::new(title, task, &prepare::SWITCH_STEPS, work).with_password()
            }
            Task::Dots(_) | Task::SignIn | Task::Unknown => return Err(NOT_HERE),
        })
    }

    fn new(
        title: impl Into<String>,
        task: Task,
        steps: &'static Steps,
        work: impl FnOnce(&Live, &Cancel, &dyn Fn()) -> Result<Outcome> + Send + 'static,
    ) -> Self {
        Self { subject: Subject::new(title, task), steps, needs_password: false, work: Box::new(work) }
    }

    /// Something with the programs of one person, and what to say about it.
    fn of_programs(
        title: String,
        task: Task,
        work: impl FnOnce(&Live, &Cancel) -> Result<String> + Send + 'static,
    ) -> Self {
        Self::new(title, task, &profiles::STEPS, |live, cancel, _| work(live, cancel).map(Outcome::Said))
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
            let ask = |question: &Question| despite.contains(&question.doubt);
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
            Ok(Outcome::switched(prepared.activate(now, live, cancel, ready)?, now))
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
            let words = ["generation", &number.to_string(), action];
            Ok(Outcome::switched(root::run(&words, live, cancel, ready, || Ok(()))?, now))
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
pub fn preparing(updates: BTreeMap<String, String>, data: &Data, wanted: &Wanted) -> Task {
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

impl Takeover {
    /// `now` is what somebody wanted.
    fn of(done: &Done, now: bool, needs_restart: bool) -> Self {
        match () {
            () if !now || done.needs_restart => Self::NextStart,
            () if needs_restart => Self::AlmostComplete,
            () => Self::Complete,
        }
    }

    pub fn word(self) -> &'static str {
        if self == Self::NextStart { "Prepared" } else { "Switched" }
    }
}

impl Outcome {
    fn switched(done: Done, now: bool) -> Self {
        let needs_restart = generations::needs_restart(generations::RUNNING);
        Self::Switched { takeover: Takeover::of(&done, now, needs_restart), failed: done.failed }
    }

    /// What to say about it, and whether that is bad.
    pub fn words(&self) -> (String, bool) {
        match self {
            Self::Prepared(prepared) if prepared.is_same => ("Nothing changes".into(), false),
            Self::Prepared(_) => ("The new system is ready".into(), false),
            Self::Switched { failed, .. } if !failed.is_empty() => {
                (format!("Switched, but this did not start: {}", failed.join(", ")), true)
            }
            Self::Switched { takeover, .. } => {
                let text = match takeover {
                    Takeover::Complete => "Your new system is running",
                    Takeover::AlmostComplete => "Done. A restart brings the last part",
                    Takeover::NextStart => "Done. The next start brings the new system",
                };
                (text.into(), false)
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{ahead::Doubt, generations::Generation};

    #[test]
    fn a_switch_can_end_in_three_ways() {
        let takeover = |starts_later: bool, now: bool, needs_restart: bool| {
            let done = Done { needs_restart: starts_later, failed: Vec::new() };
            Takeover::of(&done, now, needs_restart)
        };
        assert_eq!(takeover(false, true, false), Takeover::Complete);
        assert_eq!(takeover(false, true, true), Takeover::AlmostComplete);
        assert_eq!(takeover(true, true, true), Takeover::NextStart);
        assert_eq!(takeover(false, false, true), Takeover::NextStart);
    }

    #[test]
    fn a_system_that_is_a_generation_already() {
        let generation = Generation { number: 7, path: "/nix/store/new".into(), ..Generation::default() };
        let mut waiting = Prepared::default();
        waiting.system = "/nix/store/next".into();
        let data = Data { generations: vec![generation], prepared: Some(waiting), ..Data::default() };
        let task = |system: &str| {
            let task = Task::Activate { system: system.into(), now: true };
            Job::of(task, &data, &Settings::default()).map(|job| job.subject.task)
        };
        assert_eq!(task("/nix/store/new"), Ok(Task::GoTo { number: 7, now: true }));
        assert!(matches!(task("/nix/store/next"), Ok(Task::Activate { .. })));
        assert_eq!(task("/nix/store/old"), Err(GONE));
    }

    #[test]
    fn what_helps_comes_first() {
        let update = |names: &[&str], despite: &[Doubt]| Task::Prepare {
            updates: names.iter().map(|name| (name.to_string(), "new".into())).collect(),
            switches: Default::default(),
            programs: Vec::new(),
            despite: despite.to_vec(),
        };
        let task = update(&["home", "nixpkgs"], &[]);
        let problem = |again| Problem {
            source: Some("home".into()),
            again,
            ..Problem::new("It does not work", "Wait")
        };
        let (again, others) = (Way::Again(task.clone()), Way::Others(update(&["nixpkgs"], &[])));
        assert_eq!(ways(&task, &problem(Again::AfterChange), None), [others.clone(), again.clone()]);
        assert_eq!(ways(&task, &problem(Again::Helps), None), [again.clone(), others.clone()]);
        let anyway = Way::Anyway(update(&["home", "nixpkgs"], &[Doubt::Disk]));
        assert_eq!(ways(&task, &problem(Again::Despite(Doubt::Disk)), None), [again, anyway, others]);
        assert_eq!(ways(&Task::Unknown, &problem(Again::Helps), None), []);
    }
}
