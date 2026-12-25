//! Where a program comes from, and whether the system has replaced it while it was running. A program keeps running as
//! it is until somebody starts it again, even if an update has long brought a newer one.
//!
//! Every program in the store has a path that is only right for exactly this version, so there is nothing to guess:
//! what belongs to the running system is in its closure, and what an older system had is in the closure of that one. A
//! program that neither has comes from somewhere else, for example from the shell of a project, and is not old,
//! whatever its version is.

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    sync::Arc,
    thread::{self, JoinHandle},
};

use super::{
    generations, index,
    kernel::Tree,
    processes::{Id, Process},
    program, run,
    store::{self, STORE},
};
use crate::paths;

/// This many older systems are searched. A program cannot be older than the last start of the computer, and hardly
/// anybody updates more often than this in between.
const SYSTEMS: usize = 10;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Origin {
    /// It belongs to somebody else who does not tell, or the answer is not there yet.
    #[default]
    Unknown,
    /// It is the one that the running system has.
    Current,
    /// The system has another version by now.
    Old { now: Arc<str> },
    /// The system has the same version, but built anew, because something that it needs has changed.
    Rebuilt,
    /// From the store, but not from the system: from a shell, or from the profile of the user.
    Elsewhere,
    /// Not from the store.
    Outside,
}

type Paths = HashSet<String>;

/// Asks Nix for everything that some paths need, themselves included. Nothing if it does not know.
fn closure(paths: &[String]) -> Option<Paths> {
    if paths.is_empty() {
        return Some(Paths::new());
    }
    let mut command = run::nix(&["path-info", "--offline", "--recursive"]);
    command.args(paths);
    Some(run::read(command).ok()?.lines().map(String::from).collect())
}

/// Finds the answers. The questions to Nix take some tenths of a second, so each one is only asked if it is needed, and
/// once.
struct Judge {
    tree: Tree,
    closure: fn(&[String]) -> Option<Paths>,
    /// The profiles of the user.
    profiles: Vec<PathBuf>,
    system: String,
    current: Option<Option<Current>>,
    /// What the systems before this one had, and what the user has installed.
    former: Option<Option<Paths>>,
    own: Option<Option<Paths>>,
    /// By the paths that a shell has brought.
    shells: HashMap<Vec<String>, Option<Paths>>,
}

/// What the running system has.
struct Current {
    paths: Paths,
    /// By the name of the package.
    versions: HashMap<String, Vec<String>>,
}

#[derive(Clone, Debug)]
struct Question {
    id: Id,
    package: String,
    is_own: bool,
}

impl Judge {
    fn new(tree: Tree, system: String) -> Self {
        let (state, home) = (paths::state_home().join("nix/profiles"), paths::home());
        let profiles = vec![home.join(".nix-profile"), state.join("profile"), state.join("home-manager")];
        let (current, former, own, shells) = (None, None, None, HashMap::new());
        Self { tree, closure, profiles, system, current, former, own, shells }
    }

    /// Where Nix has no answer, there is none here.
    fn answer(&mut self, question: &Question) -> Origin {
        self.find(question).unwrap_or_default()
    }

    fn find(&mut self, question: &Question) -> Option<Origin> {
        let package = &question.package;
        let current = self.current.get_or_insert_with(|| {
            let paths = (self.closure)(std::slice::from_ref(&self.system))?;
            let mut versions: HashMap<String, Vec<String>> = HashMap::new();
            for (name, version) in paths.iter().map(|path| store::split_name(path)) {
                versions.entry(name.into()).or_default().push(version.into());
            }
            Some(Current { paths, versions })
        });
        let current = current.as_ref()?;
        if current.paths.contains(package) {
            return Some(Origin::Current);
        }
        // What the system does not have cannot have been replaced by it.
        let (name, version) = store::split_name(package);
        let Some(now) = current.versions.get(name).and_then(|versions| closest(version, versions)) else {
            return Some(Origin::Elsewhere);
        };
        let replaced = if now == version { Origin::Rebuilt } else { Origin::Old { now: now.into() } };
        let is_replaced = self.had_before(package)?
            && !self.has_own(package)?
            && !(question.is_own && self.is_from_shell(question)?);
        Some(if is_replaced { replaced } else { Origin::Elsewhere })
    }

    fn had_before(&mut self, package: &str) -> Option<bool> {
        let former = self.former.get_or_insert_with(|| {
            let links = generations::links(&self.tree.at("nix/var/nix/profiles"), "system");
            let links = links.into_iter().take(SYSTEMS).map(|(_, _, link)| link);
            let links = [self.tree.at("run/booted-system")].into_iter().chain(links);
            let mut systems: Vec<String> =
                links.filter_map(|link| fs::read_link(link).ok()).map(text).collect();
            systems.retain(|system| *system != self.system);
            systems.sort();
            systems.dedup();
            (self.closure)(&systems)
        });
        former.as_ref().map(|former| former.contains(package))
    }

    /// The user can have installed what an older system had as well.
    fn has_own(&mut self, package: &str) -> Option<bool> {
        let own = self.own.get_or_insert_with(|| {
            let targets = self.profiles.iter().filter_map(|link| fs::canonicalize(link).ok()).map(text);
            let targets: Vec<String> = targets.filter(|path| path.starts_with(STORE)).collect();
            (self.closure)(&targets)
        });
        own.as_ref().map(|own| own.contains(package))
    }

    /// Whether the process was started from a shell that brings this package. On NixOS, the usual places for programs
    /// are not in the store, so what is from there was put in front of them by a shell. A few programs do the same for
    /// themselves, and are never called old: better no answer than a wrong one.
    fn is_from_shell(&mut self, question: &Question) -> Option<bool> {
        let variables = self.tree.text(format!("proc/{}/environ", question.id.number));
        let variable =
            |name: &str| variables.split('\0').find_map(|line| line.strip_prefix(name)?.strip_prefix('='));
        let folders = variable("PATH").unwrap_or_default().split(':').chain(variable("SHELL"));
        let mut brought: Vec<String> = folders.filter_map(program::package).collect();
        if brought.contains(&question.package) {
            return Some(true);
        }
        // Programs of a development shell start others that nobody sees, such as the parts of a compiler.
        if variable("IN_NIX_SHELL").is_none() {
            return Some(false);
        }
        brought.sort();
        brought.dedup();
        let shell = self.shells.entry(brought).or_insert_with_key(|paths| (self.closure)(paths));
        shell.as_ref().map(|shell| shell.contains(&question.package))
    }
}

fn text(path: PathBuf) -> String {
    path.to_string_lossy().into_owned()
}

/// Some packages are there in several versions. The one that has replaced another looks most like it: 3.12.7 has
/// replaced 3.12.4, and not 3.13.1.
fn closest<'a>(version: &str, all: &'a [String]) -> Option<&'a str> {
    let parts = |version: &str| version.split(['.', '-', '_']).map(String::from).collect::<Vec<_>>();
    let wanted = parts(version);
    let same = |other: &str| wanted.iter().zip(parts(other)).take_while(|(one, other)| *one == other).count();
    let order = |one: &&String, other: &&String| -> Ordering {
        same(one).cmp(&same(other)).then_with(|| index::compare(one, other))
    };
    all.iter().find(|other| *other == version).or_else(|| all.iter().max_by(order)).map(String::as_str)
}

/// Knows the answers for everything that runs, and finds new ones in the background.
pub struct Origins {
    tree: Tree,
    system: String,
    known: HashMap<Id, (String, Origin)>,
    judge: Option<Judge>,
    work: Option<JoinHandle<Work>>,
}

/// The judge comes back with its answers, and knows more than before.
type Work = (Judge, Vec<(Question, Origin)>);

impl Origins {
    pub fn new(tree: Tree) -> Self {
        Self { tree, system: String::new(), known: HashMap::new(), judge: None, work: None }
    }

    /// Fills in what is known. The rest follows in one of the next looks.
    pub fn look(&mut self, processes: &mut [Process]) {
        let system = fs::read_link(self.tree.at("run/current-system")).map(text).unwrap_or_default();
        if system != self.system {
            // After an update, everything has to be asked again.
            (self.system, self.judge) = (system, None);
            self.known.clear();
        }
        if self.system.is_empty() {
            return;
        }
        if let Some(work) = self.work.take_if(|work| work.is_finished())
            && let Ok((judge, answers)) = work.join()
            && judge.system == self.system
        {
            self.judge = Some(judge);
            self.known.extend(answers.into_iter().map(|(asked, origin)| (asked.id, (asked.package, origin))));
        }
        let mut questions = Vec::new();
        for process in processes.iter_mut() {
            let Some(package) = &process.program.package else { continue };
            // It can run something else by now.
            if let Some((_, origin)) = self.known.get(&process.id).filter(|(known, _)| known == package) {
                process.origin = origin.clone();
            } else {
                let (id, package, is_own) = (process.id, package.clone(), process.is_own);
                questions.push(Question { id, package, is_own });
            }
        }
        if self.known.len() > processes.len() * 2 {
            let there: HashSet<Id> = processes.iter().map(|process| process.id).collect();
            self.known.retain(|id, _| there.contains(id));
        }
        if questions.is_empty() || self.work.is_some() {
            return;
        }
        let judge = self.judge.take();
        let mut judge = judge.unwrap_or_else(|| Judge::new(self.tree.clone(), self.system.clone()));
        self.work = Some(thread::spawn(move || {
            let answer = |question: Question| {
                let origin = judge.answer(&question);
                (question, origin)
            };
            let answers = questions.into_iter().map(answer).collect();
            (judge, answers)
        }));
    }
}

#[cfg(test)]
pub mod tests {
    use std::time::Duration;

    use super::*;
    use crate::engine::kernel::tests::Computer;

    /// A path in the store. The letter stands for how it was built.
    pub fn path(letter: char, name: &str) -> String {
        format!("{STORE}{}-{name}", letter.to_string().repeat(32))
    }

    fn system(letter: char) -> String {
        path(letter, "nixos-system-demo-26.11")
    }

    /// The system that runs, the one before it, a shell for work on something, and a profile.
    fn made_up(paths: &[String]) -> Option<Paths> {
        let new = "a:firefox-152.0 b:glibc-2.42 b:python3-3.12.7 b:python3-3.13.1 b:bash-interactive-5.3 b:gcc-14.3 \
                   b:jq-1.8";
        let old =
            "a:firefox-151.0.2 a:python3-3.12.4 a:bash-interactive-5.3 a:gcc-14.2 a:jq-1.7 a:removed-1.0";
        let closures = [
            (system('b'), new),
            (system('a'), old),
            (path('a', "gcc-wrapper-14.2"), "a:gcc-14.2"),
            (path('a', "user-environment"), "a:jq-1.7"),
        ];
        let asked = closures.into_iter().filter(|(root, _)| paths.contains(root));
        let all = asked.flat_map(|(root, names)| {
            let below = names.split(' ').filter_map(|name| name.split_once(':'));
            below
                .map(|(letter, name)| path(letter.chars().next().unwrap(), name))
                .chain([root])
                .collect::<Vec<_>>()
        });
        Some(all.collect())
    }

    fn judge(computer: &Computer) -> Judge {
        computer.link("run/booted-system", &system('a'));
        computer.link("nix/var/nix/profiles/system-7-link", &system('b'));
        let judge = Judge::new(computer.0.clone(), system('b'));
        Judge { closure: made_up, profiles: Vec::new(), ..judge }
    }

    fn origin(judge: &mut Judge, number: u32, package: String) -> Origin {
        judge.answer(&Question { id: Id { number, start: 1 }, package, is_own: true })
    }

    #[test]
    fn only_what_was_replaced_is_old() {
        let computer = Computer::new("origin");
        let mut judge = judge(&computer);
        let mut ask = |letter: char, name: &str| origin(&mut judge, 1, path(letter, name));
        let old = |version: &str| Origin::Old { now: version.into() };
        assert_eq!(ask('a', "firefox-152.0"), Origin::Current);
        assert_eq!(ask('a', "firefox-151.0.2"), old("152.0"));
        assert_eq!(ask('a', "python3-3.12.4"), old("3.12.7"));
        assert_eq!(ask('a', "bash-interactive-5.3"), Origin::Rebuilt);
        // The system never had this one, so it cannot have replaced it.
        assert_eq!(ask('c', "firefox-140.0"), Origin::Elsewhere);
        // The system does not have it any more, but nothing has taken its place.
        assert_eq!(ask('a', "removed-1.0"), Origin::Elsewhere);
        assert_eq!(ask('c', "hello-2.12"), Origin::Elsewhere);
    }

    #[test]
    fn the_user_can_have_an_older_one() {
        let computer = Computer::new("profiles");
        let mut judge = judge(&computer);
        assert_eq!(origin(&mut judge, 1, path('a', "jq-1.7")), Origin::Old { now: "1.8".into() });
        judge.own = Some(made_up(&[path('a', "user-environment")]));
        assert_eq!(origin(&mut judge, 1, path('a', "jq-1.7")), Origin::Elsewhere);
    }

    #[test]
    fn a_shell_brings_what_it_wants() {
        let computer = Computer::new("shells");
        let mut judge = judge(&computer);
        let start = |number: u32, variables: &[String]| {
            computer.write(format!("proc/{number}/environ"), variables.join("\0") + "\0");
        };
        let bin = |letter: char, name: &str| format!("{}/bin", path(letter, name));
        let system = "/run/wrappers/bin:/run/current-system/sw/bin";
        start(1, &[format!("PATH={system}"), "HOME=/home/demo".into()]);
        start(2, &[format!("PATH={}:{system}", bin('a', "python3-3.12.4"))]);
        start(3, &["IN_NIX_SHELL=impure".into(), format!("PATH={}:{system}", bin('a', "gcc-wrapper-14.2"))]);
        start(4, &[format!("SHELL={}/bash", bin('a', "bash-interactive-5.3")), format!("PATH={system}")]);
        let old = |version: &str| Origin::Old { now: version.into() };
        let mut ask = |number: u32, name: &str| origin(&mut judge, number, path('a', name));
        assert_eq!((ask(1, "python3-3.12.4"), ask(2, "python3-3.12.4")), (old("3.12.7"), Origin::Elsewhere));
        // The parts of a compiler are not named anywhere.
        assert_eq!((ask(1, "gcc-14.2"), ask(3, "gcc-14.2")), (old("14.3"), Origin::Elsewhere));
        assert_eq!(
            (ask(1, "bash-interactive-5.3"), ask(4, "bash-interactive-5.3")),
            (Origin::Rebuilt, Origin::Elsewhere)
        );
        // Something of the system is old, even if somebody started it from there.
        assert_eq!(ask(3, "firefox-151.0.2"), old("152.0"));
        // Without a process there is no shell.
        assert_eq!(ask(99, "firefox-151.0.2"), old("152.0"));
    }

    #[test]
    fn nix_has_no_answer() {
        let computer = Computer::new("no-nix");
        let nothing = Judge { closure: |_| None, ..judge(&computer) };
        // The running system is known, but not the ones before it.
        let current = |paths: &[String]| made_up(paths).filter(|_| paths == [system('b')]);
        for mut judge in [nothing, Judge { closure: current, ..judge(&computer) }] {
            assert_eq!(origin(&mut judge, 1, path('a', "firefox-151.0.2")), Origin::Unknown);
        }
    }

    #[test]
    fn the_nearest_version() {
        let all = ["3.12.7", "3.13.1", "3.9.0"].map(String::from);
        for (version, wanted) in
            [("3.12.4", "3.12.7"), ("3.13.0", "3.13.1"), ("3.10.1", "3.13.1"), ("2.7", "3.13.1")]
        {
            assert_eq!(closest(version, &all), Some(wanted));
        }
        assert_eq!(closest("1", &["1", "1.16"].map(String::from)), Some("1"));
        assert_eq!(closest("1.0", &[]), None);
    }

    fn wait(origins: &mut Origins, list: &mut [Process]) {
        while origins.work.is_some() {
            thread::sleep(Duration::from_millis(1));
            origins.look(list);
        }
    }

    #[test]
    fn answers_come_later_and_once() {
        let computer = Computer::new("origins");
        computer.link("run/current-system", &system('b'));
        let mut origins = Origins::new(computer.0.clone());
        origins.system = system('b');
        origins.judge = Some(judge(&computer));
        let program = |package: Option<String>| Arc::new(program::Program { package, ..Default::default() });
        let process = |number: u32, package: Option<String>| Process {
            id: Id { number, start: 5 },
            program: program(package),
            ..Process::default()
        };
        let mut list = [
            process(1, Some(path('a', "firefox-151.0.2"))),
            process(2, Some(path('b', "glibc-2.42"))),
            process(3, None),
        ];
        origins.look(&mut list);
        assert!(list.iter().all(|process| process.origin == Origin::Unknown));
        wait(&mut origins, &mut list);
        let old = Origin::Old { now: "152.0".into() };
        assert_eq!(
            list.each_ref().map(|process| &process.origin),
            [&old, &Origin::Current, &Origin::Unknown]
        );
        // The same process runs something else now.
        list[0].program = program(Some(path('a', "firefox-152.0")));
        origins.look(&mut list);
        wait(&mut origins, &mut list);
        assert_eq!(list[0].origin, Origin::Current);
        // Those that have ended are forgotten at some point.
        origins.look(&mut []);
        assert!(origins.known.is_empty());
    }
}
