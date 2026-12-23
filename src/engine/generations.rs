//! The versions of the system, or of a profile, that can be gone back to.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use anyhow::Result;

use super::{
    place,
    store::{self, Changes},
};

pub const PROFILES: &str = "/nix/var/nix/profiles";
pub const RUNNING: &str = "/run/current-system";
pub const BOOTED: &str = "/run/booted-system";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Generation {
    pub number: u32,
    /// Seconds since 1970.
    pub created: i64,
    pub path: String,
    /// The version of NixOS.
    pub version: String,
    pub kernel: String,
    /// In use right now.
    pub is_running: bool,
    /// What the computer started with.
    pub is_booted: bool,
    /// What the computer starts with next time.
    pub is_next: bool,
}

impl Generation {
    /// Removing one of these would hurt, so nothing here ever does.
    pub fn is_protected(&self) -> bool {
        self.is_running || self.is_booted || self.is_next
    }
}

/// The links of a profile, newest first: number, time and link.
pub fn links(folder: &Path, profile: &str) -> Vec<(u32, i64, PathBuf)> {
    let mut found: Vec<_> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let number = name.to_str()?.strip_prefix(profile)?.strip_prefix('-')?.strip_suffix("-link")?;
            let created = entry.path().symlink_metadata().ok()?.mtime();
            Some((number.parse().ok()?, created, entry.path()))
        })
        .collect();
    found.sort_by_key(|(number, ..)| std::cmp::Reverse(*number));
    found
}

/// All versions of the system, newest first. Only reads links, so it takes no time.
pub fn system() -> Vec<Generation> {
    let profiles = Path::new(PROFILES);
    let mut list: Vec<Generation> = links(profiles, "system")
        .into_iter()
        .filter_map(|(number, created, link)| {
            let path = store::target(&link)?;
            let (version, kernel) = describe(&path);
            Some(Generation { number, created, version, kernel, path, ..Default::default() })
        })
        .collect();
    let next = fs::read_link(profiles.join("system")).ok().and_then(|link| {
        link.file_name()?.to_str()?.strip_prefix("system-")?.strip_suffix("-link")?.parse().ok()
    });
    mark(&mut list, next, store::target(RUNNING).as_deref(), store::target(BOOTED).as_deref());
    list
}

/// Several generations can be the same system. Only one of them counts as the one in use.
fn mark(list: &mut [Generation], next: Option<u32>, running: Option<&str>, booted: Option<&str>) {
    let find = |path: Option<&str>| {
        let same = || list.iter().filter(|one| Some(one.path.as_str()) == path).map(|one| one.number);
        same().find(|&number| Some(number) == next).or_else(|| same().next())
    };
    let (running, booted) = (find(running), find(booted));
    for one in list {
        let is = |other: Option<u32>| other == Some(one.number);
        (one.is_running, one.is_booted, one.is_next) = (is(running), is(booted), is(next));
    }
}

/// The version of NixOS and of the kernel in a built system.
pub fn describe(path: &str) -> (String, String) {
    let version = fs::read_to_string(Path::new(path).join("nixos-version")).unwrap_or_default();
    let kernel = store::target(Path::new(path).join("kernel")).unwrap_or_default();
    (version.trim().to_string(), store::split_name(&kernel).1.to_string())
}

/// What can go if the newest `keep` versions stay. Those in use always stay.
pub fn older_than(generations: &[Generation], keep: usize) -> BTreeSet<u32> {
    generations.iter().skip(keep.max(1)).filter(|one| !one.is_protected()).map(|one| one.number).collect()
}

/// What each generation changed, given as its number, the system before and its own. `tell` gets one answer after the
/// other and says whether anybody still wants the next one. Systems never change, so answers are kept, as long as they are
/// about one of `all`.
pub fn compare(
    pairs: &[(u32, String, String)],
    all: &[(u32, String, String)],
    mut tell: impl FnMut(u32, Result<Changes>) -> bool,
) {
    let file = place::cache("changes.json");
    let mut known: BTreeMap<String, Changes> = place::recall(&file).unwrap_or_default();
    let key = |before: &str, after: &str| {
        let hash = |path: &str| path.trim_start_matches(store::STORE).chars().take(32).collect::<String>();
        format!("{} {}", hash(before), hash(after))
    };
    let mut is_new = false;
    for (number, before, after) in pairs {
        let key = key(before, after);
        let answer = match known.get(&key) {
            Some(changes) => Ok(changes.clone()),
            None if before == after => Ok(Changes::default()),
            None => store::compare(before, after).inspect(|changes| {
                known.insert(key, changes.clone());
                is_new = true;
            }),
        };
        if !tell(*number, answer) {
            break;
        }
    }
    if is_new {
        let wanted: BTreeSet<String> = all.iter().map(|(_, before, after)| key(before, after)).collect();
        known.retain(|key, _| wanted.contains(key));
        let _ = place::remember(&file, &known);
    }
}

/// Whether a system only fully takes effect after a restart, seen from what the computer started with.
pub fn needs_restart(path: &str) -> bool {
    let part = |system: &str, name: &str| store::target(Path::new(system).join(name));
    Path::new(BOOTED).exists()
        && ["kernel", "initrd", "kernel-modules"].iter().any(|name| part(BOOTED, name) != part(path, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(count: u32) -> Vec<Generation> {
        (1..=count).rev().map(|number| Generation { number, ..Default::default() }).collect()
    }

    #[test]
    fn what_is_in_use_stays() {
        let mut list = some(14);
        list[12].is_booted = true;
        assert_eq!(older_than(&list, 10).into_iter().collect::<Vec<_>>(), [1, 3, 4]);
        assert!(older_than(&list, 14).is_empty());
        // Nobody can end up without any system.
        assert_eq!(older_than(&some(3), 0).len(), 2);
    }

    #[test]
    fn the_same_system_twice_is_in_use_once() {
        let mut list = some(4);
        for (one, path) in list.iter_mut().zip(["b", "a", "b", "a"]) {
            one.path = path.into();
        }
        mark(&mut list, Some(2), Some("b"), Some("a"));
        let marks: Vec<_> = list.iter().map(|one| (one.is_running, one.is_booted, one.is_next)).collect();
        let nothing = (false, false, false);
        assert_eq!(marks, [nothing, (false, true, false), (true, false, true), nothing]);
    }

    #[test]
    fn links_are_found_by_number() {
        let folder = std::env::temp_dir().join(format!("nix-manager-links-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        for name in ["system-9-link", "system-10-link", "system", "system-x-link", "systems-1-link"] {
            std::os::unix::fs::symlink("/nowhere", folder.join(name)).unwrap();
        }
        let numbers: Vec<u32> = links(&folder, "system").into_iter().map(|(number, ..)| number).collect();
        assert_eq!(numbers, [10, 9]);
        fs::remove_dir_all(folder).unwrap();
    }
}
