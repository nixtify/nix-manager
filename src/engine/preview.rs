//! Which packages an update brings, before it is built. First a guess from the list of packages, which takes no time,
//! then the exact answer from Nix, which does.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::Result;

use super::{
    explain::Problem,
    generations,
    history::{History, Task},
    index::{self, Index},
    live::{Item, Live},
    lock::Input,
    past::Past,
    place::{self, Place},
    prepare::{self, Worked},
    store::{self, Changes, Graph, Packages},
};
use crate::util::Cancel;

/// The file that says how many seconds the exact answer took the last time.
const TOOK: &str = "exact.json";
/// Anything faster was known from before, which says nothing about the next time.
const QUICK: u64 = 3;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preview {
    /// The sources this is about, with their new revisions.
    pub updates: BTreeMap<String, String>,
    pub changes: Changes,
    pub exact: Option<Exact>,
    /// `None` as long as nobody knows.
    pub restart: Option<Restart>,
    /// Why there is nothing to guess from.
    pub trouble: Option<Problem>,
}

/// What only a restart can replace.
#[derive(Clone, Debug, PartialEq)]
pub enum Restart {
    /// The kernel, with its new version.
    Kernel(String),
    /// Something else that the computer starts with.
    Start,
    /// Nothing, as far as anybody can say before the system is built.
    Nothing,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Exact {
    pub download: u64,
    pub unpacked: u64,
    pub fetches: usize,
    pub builds: usize,
    /// Packages that no server has, so that this computer has to build them. Settings are built as well, but quickly.
    pub built_here: Vec<String>,
    /// How long these took the last times, as far as the history knows.
    pub took: BTreeMap<String, Duration>,
    /// How large the packages are that are replaced, unpacked.
    pub replaced: u64,
}

impl Preview {
    /// Nix does not name what it already has, for example from an update that was stopped halfway. The guess does.
    pub fn add_what_is_here(&mut self, guess: &Self) {
        let known: BTreeSet<String> = self.changes.list.iter().map(|change| change.name.clone()).collect();
        let missing: Vec<_> =
            guess.changes.list.iter().filter(|change| !known.contains(&change.name)).collect();
        if missing.is_empty() {
            return;
        }
        let names = fs::read_dir(store::STORE).into_iter().flatten().flatten();
        let here: HashSet<String> =
            names.filter_map(|entry| Some(entry.file_name().to_str()?.get(33..)?.to_string())).collect();
        let is_here = |change: &&store::Change| here.contains(&format!("{}-{}", change.name, change.after));
        let found: Vec<_> = missing.into_iter().filter(is_here).cloned().collect();
        self.changes.list.extend(found);
        self.changes.sort();
        self.restart = new_kernel(&kernel(), &self.changes).or(self.restart.take());
    }
}

/// Everything that is part of the running system. Reading that takes a moment, so it is done once.
pub fn installed() -> Result<Packages> {
    let system = store::target(generations::RUNNING).unwrap_or_default();
    let graph = Graph::of(&[&system])?;
    Ok(graph.packages(&graph.below([system.as_str()])))
}

/// The guess. It only knows about packages from Nixpkgs, so it is empty without that source.
pub fn guess(installed: &Packages, inputs: &[Input], updates: &BTreeMap<String, String>) -> Result<Preview> {
    let mut preview = Preview { updates: updates.clone(), ..Preview::default() };
    for input in inputs.iter().filter(|input| updates.contains_key(&input.name) && input.origin.is_nixpkgs())
    {
        if let Some(channel) = input.origin.branch().filter(|branch| index::is_channel(branch)) {
            // Whoever checks for updates gets a newer list anyway, and asking for one here takes some seconds.
            let index = Index::recall(channel).map_or_else(|| Index::update(channel), Ok)?;
            preview.changes = index.estimate(installed);
        }
    }
    // Whether anything else needs a restart, only Nix knows.
    preview.restart = new_kernel(&kernel(), &preview.changes);
    Ok(preview)
}

/// The exact answer. Nix works out the whole new system for that, but downloads only its sources.
pub fn exact(
    place: &Place,
    installed: &Packages,
    updates: &BTreeMap<String, String>,
    live: &Live,
    cancel: &Cancel,
) -> Result<Preview> {
    let start = Instant::now();
    let (worked, _) = prepare::work_out(place, updates, live, cancel, false)?;
    let seconds = start.elapsed().as_secs();
    if seconds >= QUICK {
        let _ = place::remember(&place::cache(TOOK), &seconds);
    }
    let changes = changes(installed, &worked);
    Ok(Preview {
        updates: updates.clone(),
        restart: Some(restart(&kernel(), &changes, &worked)),
        changes,
        exact: Some(summary(installed, &worked)),
        trouble: None,
    })
}

/// How many seconds the exact answer took the last time.
pub fn exact_took() -> Option<u64> {
    place::recall(&place::cache(TOOK))
}

/// The package that the kernel of the running system comes from.
fn kernel() -> String {
    let path = store::target(Path::new(generations::RUNNING).join("kernel")).unwrap_or_default();
    store::split_name(&path).0.to_string()
}

fn new_kernel(kernel: &str, changes: &Changes) -> Option<Restart> {
    let change = changes.list.iter().find(|change| change.name == kernel)?;
    Some(Restart::Kernel(change.after.clone()))
}

fn restart(kernel: &str, changes: &Changes, worked: &Worked) -> Restart {
    let starts = |path: &String| {
        let (name, _) = store::split_name(path);
        name == kernel || name.starts_with("initrd")
    };
    let other = || {
        if worked.fetches.iter().chain(&worked.builds).any(starts) {
            Restart::Start
        } else {
            Restart::Nothing
        }
    };
    new_kernel(kernel, changes).unwrap_or_else(other)
}

/// How large the installed packages are that something new comes for. Of several versions, only as many are replaced as
/// there are new ones.
fn replaced(installed: &Packages, fetches: &[String]) -> u64 {
    let mut arriving: BTreeMap<&str, usize> = BTreeMap::new();
    for path in fetches {
        *arriving.entry(store::split_name(path).0).or_default() += 1;
    }
    let sizes = arriving.into_iter().filter_map(|(name, count)| {
        let package = installed.0.get(name).filter(|package| package.count() > 0)?;
        Some(package.size / package.count() as u64 * count.min(package.count()) as u64)
    });
    sizes.sum()
}

/// How long these packages took to build the last times.
fn took(names: &[String]) -> BTreeMap<String, Duration> {
    if names.is_empty() {
        return BTreeMap::new();
    }
    // It asks about builds only, and those count from every kind of job.
    let past = Past::read(&History::open(), &Task::CleanUp);
    let known = names.iter().filter_map(|name| {
        let item = Item { name: name.clone(), version: "new".into(), ..Item::default() };
        Some((name.clone(), past.build(&item)?))
    });
    known.collect()
}

fn summary(installed: &Packages, worked: &Worked) -> Exact {
    let built_here = built_here(&worked.builds);
    Exact {
        download: worked.download,
        unpacked: worked.unpacked,
        fetches: worked.fetches.len(),
        builds: worked.builds.len(),
        took: took(&built_here),
        built_here,
        replaced: replaced(installed, &worked.fetches),
    }
}

/// Names of real packages. Most of what is built are settings, with names that only look as if they had a version.
pub(super) fn built_here(recipes: &[String]) -> Vec<String> {
    let names = recipes.iter().filter_map(|path| {
        let path = path.trim_end_matches(".drv");
        let (name, version) = store::split_name(path);
        let is_setting =
            ["nixos-", "initrd", "etc-", "fc-", "unit-"].iter().any(|start| name.starts_with(start))
                || [".conf", ".rules", store::COMPLETIONS, "-man"].iter().any(|end| path.ends_with(end));
        // The modules of a kernel are only gathered, and "dbus-1" are its settings.
        let is_package = version.len() > 1 && !store::is_archive(version) && !path.contains("-modules");
        (is_package && !is_setting).then(|| name.to_string())
    });
    names.collect::<BTreeSet<_>>().into_iter().collect()
}

/// Compares what will arrive with what is there.
fn changes(installed: &Packages, worked: &Worked) -> Changes {
    let mut arriving: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for path in worked.fetches.iter().chain(&worked.builds) {
        let (name, version) = store::split_name(path.trim_end_matches(".drv"));
        if !version.is_empty() {
            arriving.entry(name).or_default().insert(version);
        }
    }
    index::updates(installed, |name| {
        arriving.get(name).into_iter().flatten().map(|version| (true, *version)).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::store::Package;

    #[test]
    fn only_newer_versions_of_what_is_there() {
        let mut installed = Packages::default();
        for (name, version) in [("mpv", "0.41"), ("mesa", "26.2"), ("same", "1")] {
            let package = Package { versions: BTreeSet::from([version.to_string()]), ..Default::default() };
            installed.0.insert(name.into(), package);
        }
        let hash = "/nix/store/00qyr7b83jxs7chgnazgzlncj36812jr-";
        let worked = Worked {
            fetches: ["mpv-0.42", "mesa-26.3", "gcc-15.1", "same-1"]
                .map(|name| format!("{hash}{name}"))
                .into(),
            builds: vec![format!("{hash}etc.drv")],
            ..Worked::default()
        };
        let list = changes(&installed, &worked).list;
        let list: Vec<_> = list.iter().map(|one| (one.name.as_str(), one.after.as_str())).collect();
        assert_eq!(list, [("mesa", "26.3"), ("mpv", "0.42")]);
    }

    #[test]
    fn a_restart_is_for_what_the_computer_starts_with() {
        let path = |name: &str| format!("/nix/store/00qyr7b83jxs7chgnazgzlncj36812jr-{name}");
        let worked = |names: &[&str]| Worked {
            fetches: names.iter().map(|name| path(name)).collect(),
            ..Worked::default()
        };
        let mut installed = Packages::default();
        let package = Package { versions: BTreeSet::from(["7.2.2".to_string()]), ..Default::default() };
        installed.0.insert("linux".into(), package);
        let say = |names: &[&str]| {
            let worked = worked(names);
            restart("linux", &changes(&installed, &worked), &worked)
        };
        assert_eq!(say(&["linux-7.2.4", "mpv-1"]), Restart::Kernel("7.2.4".into()));
        // The same version, made in another way.
        assert_eq!(say(&["linux-7.2.2"]), Restart::Start);
        assert_eq!(say(&["initrd-linux-7.2.2.drv"]), Restart::Start);
        assert_eq!(say(&["mpv-1", "linux-pam-1.7"]), Restart::Nothing);
    }

    #[test]
    fn what_stays_is_not_replaced() {
        let package = |size: u64, count: usize| Package {
            size,
            paths: (0..count).map(|at| at.to_string()).collect(),
            ..Default::default()
        };
        let mut installed = Packages::default();
        installed.0.insert("mpv".into(), package(80, 1));
        installed.0.insert("python3".into(), package(300, 3));
        let new = ["mpv-2", "mpv-2-man", "python3-3.14", "gcc-15"];
        let new = new.map(|name| format!("/nix/store/00qyr7b83jxs7chgnazgzlncj36812jr-{name}"));
        assert_eq!(replaced(&installed, &new), 180);
    }

    #[test]
    fn only_real_packages_are_built() {
        let recipes = [
            "etc",
            "unit-dbus.service",
            "own-1.2",
            "own-1.2.tar.gz",
            "linux-7.2-modules",
            "btop-1.4_fish-completions",
            "dbus-1",
            "etc-x.d-10-a.rules",
            "nixos-system-x-26.11",
        ]
        .map(|name| format!("/nix/store/00qyr7b83jxs7chgnazgzlncj36812jr-{name}.drv"));
        assert_eq!(built_here(&recipes), ["own"]);
    }
}
