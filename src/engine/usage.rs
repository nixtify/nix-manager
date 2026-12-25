//! What takes how much room in the store, and what would give some of it back.
//!
//! Most of what one thing needs is needed by others as well. So there are two numbers for everything: how large it is
//! with all it needs, and what becomes free without it. Only the second one can be added up.

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    path::Path,
    process::Command,
    sync::Arc,
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::{
    check::now,
    generations::{self, Generation, older_than},
    groups::groups,
    index,
    kernel::Tree,
    links::{self, Link},
    processes::{Process, Table},
    run, storage,
    store::{self, Graph, Package, Packages, Set},
};

/// So many packages of a part are listed. The others are one number.
const LISTED: usize = 200;
/// After a day nobody asks any more what the last clean up has brought.
const FRESH: i64 = 86_400;

/// Why something is in the store. A path counts for the first of these that needs it, and only there. So the older
/// generations have just what goes together with them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Part {
    /// The running system, and what the computer has started with and starts with next.
    #[default]
    System,
    /// What the user has installed.
    Programs,
    /// Builds that a link keeps, and what runs right now.
    Other,
    Older,
    /// Nothing needs it.
    Free,
}

impl Part {
    pub const ALL: [Self; 5] = [Self::System, Self::Programs, Self::Other, Self::Older, Self::Free];
}

/// A package, or several versions of it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    /// The newest one is the last. Empty for things without a version, such as settings.
    pub versions: Vec<String>,
    /// How many paths it has in the store.
    pub paths: usize,
    pub size: u64,
}

/// The packages of a part, the largest first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Content {
    pub largest: Vec<Item>,
    /// How many others there are, and their size together.
    pub others: (usize, u64),
}

impl Content {
    pub fn count(&self) -> usize {
        self.largest.len() + self.others.0
    }
}

/// Builds that somebody has a link to.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Holder {
    pub link: Link,
    /// With everything that it needs.
    pub whole: u64,
    /// What nothing else needs.
    pub alone: u64,
}

/// The store before the last clean up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Before {
    pub time: i64,
    pub total: u64,
}

/// Everything that is known about the store, in bytes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub time: i64,
    pub total: u64,
    pub system: u64,
    pub programs: u64,
    pub other: u64,
    pub older: u64,
    pub free: u64,
    /// How many packages the running system has.
    pub packages: usize,
    pub contents: BTreeMap<Part, Content>,
    /// For each generation: the size of all it needs, and what would become free without it.
    pub generations: BTreeMap<u32, (u64, u64)>,
    /// What goes with the older generations if only so many of them stay, counted from zero.
    pub without_older: Vec<u64>,
    pub holders: Vec<Holder>,
    /// Programs that run and are the only ones that still need something, and how much that is.
    pub running: (Vec<String>, u64),
    /// Whether Nix takes care on its own of files that are there twice.
    pub is_optimised: bool,
    pub before: Option<Before>,
}

impl Usage {
    pub fn of(&self, part: Part) -> u64 {
        match part {
            Part::System => self.system,
            Part::Programs => self.programs,
            Part::Other => self.other,
            Part::Older => self.older,
            Part::Free => self.free,
        }
    }

    /// What several builds and programs need together. It only goes with the last of them.
    pub fn shared(&self) -> u64 {
        let alone = self.holders.iter().map(|holder| holder.alone).sum::<u64>() + self.running.1;
        self.other.saturating_sub(alone)
    }

    /// The older generations that can go, and what that brings. At least two stay, because one of them is the way back.
    pub fn older_ones(&self, list: &[Generation], keep: usize) -> (BTreeSet<u32>, u64) {
        let keep = if older_than(list, keep).is_empty() { keep.min(2) } else { keep.max(1) };
        let size = self.without_older.get(keep).copied().unwrap_or_default();
        (older_than(list, keep), size)
    }

    /// What is left after a clean up, as long as nobody has looked at the store again.
    pub fn clean(&mut self) {
        self.before = Some(Before { time: now(), total: self.total });
        self.total = self.total.saturating_sub(self.free);
        self.free = 0;
        self.contents.remove(&Part::Free);
    }

    /// Takes over how it was before, which a look into the store cannot find out.
    pub fn follow(&mut self, before: Option<Before>) {
        let is_fresh = |before: &Before| before.total > self.total && self.time - before.time < FRESH;
        self.before = before.filter(is_fresh);
    }
}

/// The store with everything in it, to find out what goes together with something.
#[derive(Clone)]
pub struct Store {
    graph: Arc<Graph>,
    generations: Vec<(Generation, Set)>,
    system: Set,
    programs: Set,
    links: Vec<(Link, Set)>,
    running: Running,
    is_optimised: bool,
}

/// What runs right now.
#[derive(Clone)]
struct Running {
    /// Those that are the reason why something is still there.
    names: Vec<String>,
    set: Set,
}

/// A link that keeps something alive, and what it leads to.
type Root = (String, String);

fn roots() -> Result<Vec<Root>> {
    let mut command = Command::new("nix-store");
    command.args(["--gc", "--print-roots"]);
    run::clean(&mut command);
    let text = run::read(command).context("Nix does not say what is still needed")?;
    let plain = |text: &str| text.trim().trim_matches('"').to_string();
    let lines = text.lines().filter_map(|line| line.split_once(" -> "));
    Ok(lines.map(|(from, to)| (plain(from), plain(to))).collect())
}

/// What a root belongs to.
#[derive(Debug, PartialEq, Eq)]
enum Owner {
    System,
    Generation,
    Programs,
    Running,
    Link,
}

impl Owner {
    fn of(root: &str) -> Self {
        let after = |start: &str| root.strip_prefix(generations::PROFILES)?.strip_prefix(start);
        let is_below =
            |folder: &str| Path::new(root).ancestors().skip(1).any(|above| above.ends_with(folder));
        match () {
            // Nix tells only some people which processes it means, and has something in brackets for the others.
            () if root.starts_with("/proc/") || root.starts_with('{') => Self::Running,
            () if after("/system-")
                .is_some_and(|rest| rest.starts_with(|digit: char| digit.is_numeric())) =>
            {
                Self::Generation
            }
            () if after("/system").is_some() => Self::System,
            () if [generations::RUNNING, generations::BOOTED].contains(&root) => Self::System,
            () if root.ends_with("-link") && is_below("profiles") => Self::Programs,
            () if is_below("home-manager/gcroots") => Self::Programs,
            () => Self::Link,
        }
    }
}

/// The number in "/proc/1234/maps".
fn process(root: &str) -> Option<u32> {
    root.strip_prefix("/proc/")?.split('/').next()?.parse().ok()
}

impl Store {
    /// Reads everything. With a big store that takes a few seconds.
    pub fn read(list: &[Generation]) -> Result<Self> {
        let graph = Graph::everything()?;
        let mut roots = roots()?;
        // Nix has found itself as well while it was looking, and is gone by now.
        roots.retain(|(root, _)| {
            process(root).is_none_or(|id| Path::new("/proc").join(id.to_string()).exists())
        });
        let now = [generations::RUNNING, generations::BOOTED];
        roots.extend(now.iter().filter_map(|link| Some((link.to_string(), store::target(link)?))));
        let processes = Table::new(Tree::default()).look(1, &[]);
        let is_optimised = storage::optimises_itself();
        Ok(Self { is_optimised, ..Self::of(graph, list, &roots, processes) })
    }

    fn of(graph: Graph, list: &[Generation], roots: &[Root], processes: Vec<Process>) -> Self {
        let below = |path: &str| graph.below([path]);
        let generations: Vec<(Generation, Set)> =
            list.iter().map(|one| (one.clone(), below(&one.path))).collect();
        let (mut system, mut programs, mut running) =
            (Vec::<&str>::new(), Vec::<&str>::new(), Vec::<&str>::new());
        system.extend(list.iter().filter(|one| one.is_protected()).map(|one| one.path.as_str()));
        let (mut linked, mut numbers) = (BTreeMap::<&str, Vec<&str>>::new(), BTreeSet::new());
        for (root, path) in roots.iter().filter(|(_, path)| graph.has(path)) {
            match Owner::of(root) {
                Owner::Generation if list.iter().any(|one| one.path == *path) => {}
                // The list does not know one that is so new, but it is there and stays.
                Owner::Generation | Owner::System => system.push(path),
                Owner::Programs => programs.push(path),
                Owner::Running => {
                    running.push(path);
                    numbers.extend(process(root));
                }
                Owner::Link => linked.entry(path).or_default().push(root),
            }
        }
        // All of a kind at once. One after the other would go through the same packages hundreds of times.
        let [system, programs, running] = [system, programs, running].map(|paths| graph.below(paths));
        let links =
            linked.iter().map(|(target, places)| (links::read(target, places), below(target))).collect();
        let running = Running { names: Vec::new(), set: running };
        let graph = Arc::new(graph);
        let mut store = Self { graph, generations, system, programs, links, running, is_optimised: false };
        store.running.names = store.holding(processes, &numbers);
        store
    }

    /// The names of the programs without which something would become free. `numbers` are those that Nix has named.
    fn holding(&self, processes: Vec<Process>, numbers: &BTreeSet<u32>) -> Vec<String> {
        let mut others = self.lasting();
        self.links.iter().for_each(|(_, set)| others.join(set));
        let only = self.running.set.without(&others);
        if only.is_empty() {
            return Vec::new();
        }
        // Many processes are of the same few packages.
        let packages: BTreeSet<&str> =
            processes.iter().filter_map(|process| process.program.package.as_deref()).collect();
        let needed: BTreeSet<String> = packages
            .into_iter()
            .filter(|package| !self.graph.below([*package]).both(&only).is_empty())
            .map(String::from)
            .collect();
        let is_holding = |process: &Process| match &process.program.package {
            Some(package) => needed.contains(package.as_str()),
            None => numbers.contains(&process.id.number),
        };
        let groups = groups(processes).into_iter();
        groups.filter(|group| group.processes.iter().any(is_holding)).map(|group| group.name).collect()
    }

    /// What stays whatever happens to links and programs.
    fn lasting(&self) -> Set {
        let mut all = self.system.clone();
        all.join(&self.programs);
        self.generations.iter().for_each(|(_, set)| all.join(set));
        all
    }

    /// The same store without a link.
    pub fn without(&self, link: &Link) -> Self {
        let mut store = self.clone();
        store.links.retain(|(other, _)| other.target != link.target);
        store
    }

    /// The same store with a link that it did not have.
    pub fn with(&self, link: &Link) -> Self {
        let mut store = self.without(link);
        store.links.push((link.clone(), self.graph.below([link.target.as_str()])));
        store
    }

    /// Weighs everything. That only takes a moment.
    pub fn usage(&self) -> Usage {
        let graph = &self.graph;
        let union = |sets: &mut dyn Iterator<Item = &Set>| {
            let mut all = graph.nothing();
            sets.for_each(|set| all.join(set));
            all
        };
        let other = union(&mut self.links.iter().map(|(_, set)| set).chain([&self.running.set]));
        let older = union(&mut self.generations.iter().map(|(_, set)| set));
        let (mut counted, mut contents) = (graph.nothing(), BTreeMap::new());
        let mut next = |part: Part, set: &Set| {
            let own = set.without(&counted);
            counted.join(&own);
            contents.insert(part, Content::of(graph.packages(&own)));
            graph.size(&own)
        };
        let system = next(Part::System, &self.system);
        let programs = next(Part::Programs, &self.programs);
        let other = next(Part::Other, &other);
        let older = next(Part::Older, &older);
        let free = next(Part::Free, &graph.all());

        let list: Vec<Generation> = self.generations.iter().map(|(one, _)| one.clone()).collect();
        let without_older = |keep: usize| {
            let chosen = older_than(&list, keep);
            self.freed(&|number| chosen.contains(&number))
        };
        let weigh_generation = |(one, set): &(Generation, Set)| {
            (one.number, (graph.size(set), self.freed(&|number| number == one.number)))
        };
        let (holders, alone) = self.holders();
        Usage {
            time: now(),
            total: graph.total(),
            system,
            programs,
            other,
            older,
            free,
            packages: graph.packages(&self.system).0.len(),
            contents,
            generations: self.generations.iter().map(weigh_generation).collect(),
            without_older: (0..=list.len()).map(without_older).collect(),
            holders,
            running: (self.running.names.clone(), alone),
            is_optimised: self.is_optimised,
            before: None,
        }
    }

    /// What each link keeps, the one that would bring most first, and what only running programs need.
    fn holders(&self) -> (Vec<Holder>, u64) {
        // What at least one of them needs, and what at least two of them do.
        let (mut once, mut often) = (self.graph.nothing(), self.lasting());
        for set in self.links.iter().map(|(_, set)| set).chain([&self.running.set]) {
            often.join(&once.both(set));
            once.join(set);
        }
        let alone = |set: &Set| self.graph.size(&set.without(&often));
        let holder = |(link, set): &(Link, Set)| Holder {
            link: link.clone(),
            whole: self.graph.size(set),
            alone: alone(set),
        };
        let mut holders: Vec<Holder> = self.links.iter().map(holder).collect();
        holders.sort_by_key(|holder| Reverse(holder.alone));
        (holders, alone(&self.running.set))
    }

    /// How much becomes free without the chosen generations.
    pub fn freed(&self, is_chosen: &dyn Fn(u32) -> bool) -> u64 {
        let (mut kept, mut gone) = (self.system.clone(), self.graph.nothing());
        kept.join(&self.programs);
        kept.join(&self.running.set);
        self.links.iter().for_each(|(_, set)| kept.join(set));
        for (one, set) in &self.generations {
            if is_chosen(one.number) { gone.join(set) } else { kept.join(set) }
        }
        self.graph.size(&gone.without(&kept))
    }
}

impl Content {
    fn of(packages: Packages) -> Self {
        let item = |(name, package): (String, Package)| {
            let (paths, size) = (package.count(), package.size);
            let mut versions: Vec<String> = package.versions.into_iter().collect();
            versions.sort_by(|one, other| index::compare(one, other));
            Item { name, versions, paths, size }
        };
        let mut largest: Vec<Item> = packages.0.into_iter().map(item).collect();
        largest.sort_by_key(|item| Reverse(item.size));
        let others = largest.split_off(largest.len().min(LISTED));
        Self { others: (others.len(), others.iter().map(|item| item.size).sum()), largest }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{processes::Id, program::Program, store::sample, store::sample_path as path};

    fn graph() -> Graph {
        sample(&[
            ("glibc-2.42", 1, &[]),
            ("system-3", 2, &["glibc-2.42"]),
            ("system-2", 4, &["glibc-2.42", "mesa-1.0"]),
            ("system-1", 8, &["glibc-2.42", "mesa-1.0", "linux-6.0"]),
            ("mesa-1.0", 16, &[]),
            ("linux-6.0", 32, &[]),
            ("profile", 64, &["glibc-2.42"]),
            // Two builds that have something in common, and one that has something from an older system as well.
            ("tool-1.0", 128, &["glibc-2.42", "llvm-20"]),
            ("other-1.0", 256, &["llvm-20", "linux-6.0"]),
            ("llvm-20", 512, &[]),
            ("mpv-0.40", 1024, &["glibc-2.42"]),
            ("firefox-160.0", 2048, &["glibc-2.42"]),
            ("firefox-159.0", 4096, &[]),
        ])
    }

    fn generation(number: u32) -> Generation {
        let is_running = number == 3;
        Generation { number, path: path(&format!("system-{number}")), is_running, ..Generation::default() }
    }

    fn store() -> Store {
        let roots = [
            ("/run/current-system", "system-3"),
            ("/nix/var/nix/profiles/system-3-link", "system-3"),
            ("/nix/var/nix/profiles/system-2-link", "system-2"),
            ("/nix/var/nix/profiles/system-1-link", "system-1"),
            ("/home/demo/.local/state/nix/profiles/profile-1-link", "profile"),
            ("/home/demo/tool/result", "tool-1.0"),
            ("/home/demo/tool/copy/result", "tool-1.0"),
            ("/home/demo/other/result", "other-1.0"),
            ("{censored}", "mpv-0.40"),
            ("{censored}", "glibc-2.42"),
        ];
        let roots: Vec<Root> = roots.iter().map(|(root, name)| (root.to_string(), path(name))).collect();
        let list = [3, 2, 1].map(generation);
        let process = |number, name: &str, package: &str| {
            let program = Program {
                name: name.into(),
                family: name.into(),
                package: Some(path(package)),
                ..Program::default()
            };
            Process { id: Id { number, start: 1 }, program: Arc::new(program), ..Process::default() }
        };
        Store::of(
            graph(),
            &list,
            &roots,
            vec![process(7, "mpv", "mpv-0.40"), process(8, "nix", "glibc-2.42")],
        )
    }

    fn sum(usage: &Usage) -> u64 {
        Part::ALL.into_iter().map(|part| usage.of(part)).sum()
    }

    #[test]
    fn the_parts_are_the_whole() {
        let usage = store().usage();
        assert_eq!(usage.total, 8191);
        assert_eq!(sum(&usage), usage.total);
        let parts = Part::ALL.map(|part| usage.of(part));
        assert_eq!(parts, [2 + 1, 64, 128 + 256 + 512 + 32 + 1024, 4 + 8 + 16, 2048 + 4096]);
        for part in Part::ALL {
            let content = &usage.contents[&part];
            let listed: u64 = content.largest.iter().map(|item| item.size).sum();
            assert_eq!(listed + content.others.1, usage.of(part), "{part:?}");
        }
    }

    #[test]
    fn what_goes_with_each_adds_up() {
        let usage = store().usage();
        let tool = &usage.holders[1];
        assert_eq!((tool.link.target.as_str(), tool.link.places.len()), (&*path("tool-1.0"), 2));
        assert_eq!((tool.whole, tool.alone), (128 + 512 + 1, 128));
        // The kernel is a part of an older system, so it stays without this build.
        assert_eq!((usage.holders[0].whole, usage.holders[0].alone), (256 + 512 + 32, 256));
        assert_eq!(usage.running, (vec!["mpv".to_string()], 1024));
        assert_eq!(usage.shared(), 512 + 32);
        let alone: u64 = usage.holders.iter().map(|holder| holder.alone).sum();
        assert_eq!(alone + usage.running.1 + usage.shared(), usage.other);
    }

    #[test]
    fn letting_go_brings_what_was_promised() {
        let before = store();
        let usage = before.usage();
        let store = before.without(&usage.holders[0].link);
        let after = store.usage();
        assert_eq!(after.free - usage.free, usage.holders[0].alone);
        assert_eq!((sum(&after), after.total), (usage.total, usage.total));
        // Now it is the only one that needs what both had.
        assert_eq!(after.holders[0].alone, 128 + 512);
        let last = store.without(&after.holders[0].link).usage();
        assert_eq!(last.free - usage.free, 256 + 128 + 512);
        let again = store.with(&usage.holders[0].link).usage();
        assert_eq!((again.holders, again.contents), (usage.holders, usage.contents));
    }

    #[test]
    fn older_generations_go_together() {
        let (store, list) = (store(), [3, 2, 1].map(generation));
        let usage = store.usage();
        // One of them is the way back.
        assert_eq!(usage.older_ones(&list, 10), (BTreeSet::from([1]), 8));
        assert_eq!(usage.older_ones(&list, 1), (BTreeSet::from([1, 2]), usage.older));
        assert_eq!(usage.generations[&1], (8 + 1 + 16 + 32, 8));
        assert_eq!(store.freed(&|number| number < 3), usage.older);
        assert_eq!(Usage::default().older_ones(&list[..1], 10), (BTreeSet::new(), 0));
    }

    #[test]
    fn versions_are_one_row() {
        let usage = store().usage();
        let [item] = &usage.contents[&Part::Free].largest[..] else { panic!("one package") };
        assert_eq!((item.name.as_str(), item.size, item.paths), ("firefox", 2048 + 4096, 2));
        assert_eq!(item.versions, ["159.0", "160.0"]);
    }

    #[test]
    fn owners() {
        for (root, owner) in [
            ("/run/current-system", Owner::System),
            ("/nix/var/nix/profiles/system", Owner::System),
            ("/nix/var/nix/profiles/system-profiles/test-1-link", Owner::System),
            ("/nix/var/nix/profiles/system-12-link", Owner::Generation),
            ("/nix/var/nix/profiles/per-user/root/channels-1-link", Owner::Programs),
            ("/home/demo/.local/state/nix/profiles/home-manager-3-link", Owner::Programs),
            ("/home/demo/.local/state/home-manager/gcroots/current-home", Owner::Programs),
            ("/proc/812/maps", Owner::Running),
            ("{lsof}", Owner::Running),
            ("/home/demo/home-manager/result", Owner::Link),
            ("/home/demo/profiles/result", Owner::Link),
            ("/home/demo/tool/.direnv/flake-profile-1-link", Owner::Link),
        ] {
            assert_eq!(Owner::of(root), owner, "{root}");
        }
        assert_eq!((process("/proc/812/maps"), process("/home/demo/result")), (Some(812), None));
    }

    #[test]
    fn a_clean_up_is_remembered_for_a_day() {
        let mut usage = store().usage();
        let total = usage.total;
        usage.clean();
        assert_eq!((usage.total, usage.free, sum(&usage)), (2047, 0, usage.total));
        let next = |total, later| {
            let mut next = Usage { total, time: now() + later, ..Usage::default() };
            next.follow(usage.before);
            next.before.map(|before| before.total)
        };
        assert_eq!(next(2047, 60), Some(total));
        assert_eq!((next(2047, FRESH + 60), next(total, 60)), (None, None));
    }
}
