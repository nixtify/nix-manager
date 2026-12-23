//! Which packages an update brings, before it is built. First a guess from the list of packages, which takes no time,
//! then the exact answer from Nix, which does.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
};

use anyhow::Result;

use super::{
    generations,
    index::{self, Index},
    live::Live,
    lock::Input,
    place::Place,
    prepare::{self, Worked},
    store::{self, Changes, Graph, Packages},
};
use crate::util::Cancel;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preview {
    /// The sources this is about, with their new revisions.
    pub updates: BTreeMap<String, String>,
    pub changes: Changes,
    pub exact: Option<Exact>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Exact {
    pub download: u64,
    pub unpacked: u64,
    pub fetches: usize,
    pub builds: usize,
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
            preview.changes = Index::update(channel)?.estimate(installed);
        }
    }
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
    let (worked, _) = prepare::work_out(place, updates, live, cancel, false)?;
    Ok(Preview {
        updates: updates.clone(),
        changes: changes(installed, &worked),
        exact: Some(summary(&worked)),
    })
}

fn summary(worked: &Worked) -> Exact {
    Exact {
        download: worked.download,
        unpacked: worked.unpacked,
        fetches: worked.fetches.len(),
        builds: worked.builds.len(),
    }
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
}
