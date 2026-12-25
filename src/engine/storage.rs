//! What takes how much room, and how to get some of it back.

use std::{
    collections::BTreeMap,
    ffi::CString,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::{
    changed::Changed,
    explain::Problem,
    generations::{self, Generation},
    live::{ItemKind, ItemState, Live},
    nixlog::{self, Reader},
    run,
    store::{self, Graph, Set},
};
use crate::util::Cancel;

/// Everything that is known about the store, in bytes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub time: i64,
    pub total: u64,
    /// The running system and what the computer starts with.
    pub system: u64,
    /// Only needed by older generations.
    pub older: u64,
    pub profiles: u64,
    /// Kept by something else, such as links of builds in a project.
    pub other: u64,
    /// Not needed by anything.
    pub free: u64,
    pub paths: usize,
    /// How many packages the running system has.
    pub packages: usize,
    /// For each generation: the size of all it needs, and what would become free without it.
    pub generations: BTreeMap<u32, (u64, u64)>,
    /// The biggest packages of the running system.
    pub biggest: Vec<(String, String, u64)>,
    /// What keeps things alive besides generations and profiles.
    pub keepers: Vec<(String, u64)>,
}

/// The store with everything in it, to find out what a selection of generations would free.
pub struct Store {
    graph: Graph,
    generations: Vec<(u32, Set)>,
    /// What is needed by anything that is not a generation.
    rest: Set,
}

/// The size of a disk and what is left of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Disk {
    pub size: u64,
    pub left: u64,
}

pub fn disk() -> Option<Disk> {
    room("/nix/store")
}

/// The room on the disk that a folder is on.
pub fn room(path: &str) -> Option<Disk> {
    let path = CString::new(path).ok()?;
    let mut data = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: The path ends with a zero, and the result is only read if the call says that it filled it in.
    let data = unsafe {
        if libc::statvfs(path.as_ptr(), data.as_mut_ptr()) != 0 {
            return None;
        }
        data.assume_init()
    };
    let block = data.f_frsize as u64;
    Some(Disk { size: data.f_blocks as u64 * block, left: data.f_bavail as u64 * block })
}

/// Links that keep things alive: from where, and to what.
fn roots() -> Vec<(String, String)> {
    let mut command = Command::new("nix-store");
    command.args(["--gc", "--print-roots"]);
    run::clean(&mut command);
    let text = run::read(command).unwrap_or_default();
    text.lines()
        .filter_map(|line| line.split_once(" -> "))
        .map(|(from, to)| {
            (from.trim().trim_matches('"').to_string(), to.trim().trim_matches('"').to_string())
        })
        .collect()
}

impl Store {
    /// Reads everything. With a big store that takes a few seconds.
    pub fn read(generations: &[Generation]) -> Result<(Self, Usage)> {
        let graph = Graph::everything()?;
        let all_roots = roots();
        let below = |paths: &[&str]| graph.below(paths.iter().copied());
        let sets: Vec<(u32, Set)> = generations.iter().map(|one| (one.number, below(&[&one.path]))).collect();

        let mut system = graph.nothing();
        for one in generations.iter().filter(|one| one.is_protected()) {
            system.join(&below(&[&one.path]));
        }
        for path in [generations::RUNNING, generations::BOOTED].iter().filter_map(super::store::target) {
            system.join(&below(&[&path]));
        }
        let mut older = graph.nothing();
        sets.iter().for_each(|(_, set)| older.join(set));

        let is_system =
            |link: &str| link.starts_with("/nix/var/nix/profiles/system") || link.starts_with("/run/");
        let is_profile = |link: &str| link.contains("/profiles/") || link.contains("home-manager");
        let (mut profiles, mut other, mut rest) = (graph.nothing(), graph.nothing(), graph.nothing());
        let mut running = graph.nothing();
        let mut keepers = BTreeMap::new();
        for (link, path) in all_roots.iter().filter(|(_, path)| graph.has(path)) {
            let set = below(&[path]);
            if !link.starts_with("/nix/var/nix/profiles/system-") {
                rest.join(&set);
            }
            if is_profile(link) && !is_system(link) {
                profiles.join(&set);
            } else if link.starts_with("/proc/") || link.starts_with('{') {
                running.join(&set);
                other.join(&set);
            } else if !is_system(link) {
                keepers.insert(link.clone(), graph.size(&set.without(&older)));
                other.join(&set);
            } else {
                system.join(&set.without(&older));
            }
        }
        rest.join(&system);
        keepers.insert("Programs that are running".to_string(), graph.size(&running.without(&older)));

        // Each byte counts once, for the most important thing that needs it.
        let mut counted = system.clone();
        let mut next = |set: &Set| {
            let size = graph.size(&set.without(&counted));
            counted.join(set);
            size
        };
        let (older_size, profiles_size, other_size) = (next(&older), next(&profiles), next(&other));
        let (total, needed) = (graph.total(), graph.size(&counted));
        let mut keepers: Vec<(String, u64)> = keepers.into_iter().filter(|(_, size)| *size > 0).collect();
        keepers.sort_by_key(|(_, size)| std::cmp::Reverse(*size));
        keepers.truncate(20);

        let packages = graph.packages(&system);
        let mut biggest: Vec<(String, String, u64)> = packages
            .0
            .into_iter()
            .map(|(name, package)| {
                (name, package.versions.into_iter().collect::<Vec<_>>().join(", "), package.size)
            })
            .collect();
        let package_count = biggest.len();
        biggest.sort_by_key(|(_, _, size)| std::cmp::Reverse(*size));
        biggest.truncate(40);

        let store = Self { generations: sets, rest, graph };
        let sizes = store.generations.iter().map(|(number, set)| {
            let alone = store.freed(&|other| other == *number);
            (*number, (store.graph.size(set), alone))
        });
        let usage = Usage {
            time: super::check::now(),
            total,
            system: store.graph.size(&system),
            older: older_size,
            profiles: profiles_size,
            other: other_size,
            free: total.saturating_sub(needed),
            paths: store.graph.len(),
            generations: sizes.collect(),
            packages: package_count,
            biggest,
            keepers,
        };
        Ok((store, usage))
    }

    /// How much becomes free without the chosen generations.
    pub fn freed(&self, is_chosen: &dyn Fn(u32) -> bool) -> u64 {
        let (mut kept, mut gone) = (self.rest.clone(), self.graph.nothing());
        for (number, set) in &self.generations {
            if is_chosen(*number) { gone.join(set) } else { kept.join(set) }
        }
        self.graph.size(&gone.without(&kept))
    }
}

pub const LOOK_AROUND: &str = "Look around";
pub const DELETE: &str = "Delete";
pub const LINK: &str = "Link the same files";
pub const CLEAN_STEPS: [(&str, &str); 2] = [(LOOK_AROUND, "search"), (DELETE, "delete")];
pub const REMOVE: &str = "Remove";
pub const REMOVE_STEPS: [(&str, &str); 2] = [(super::prepare::PASSWORD, "lock"), (REMOVE, "delete")];
pub const OPTIMISE_STEPS: [(&str, &str); 1] = [(LINK, "link")];

/// Deletes everything that nothing needs. The answer is how many bytes that gave back.
pub fn collect(expected: u64, live: &Live, cancel: &Cancel) -> Result<u64> {
    live.step(LOOK_AROUND, "Finding out what is still needed");
    let before = disk();
    // The disk itself only notices much later that something is gone.
    let store = Graph::everything().ok();
    if let Some(store) = &store {
        live.result(format!("{} parts in the store", nixlog::figure(store.len())));
        live.line("In the store", format!("{} parts", nixlog::figure(store.len())));
    }
    let mut gone = 0;
    let mut command = run::nix(&["store", "gc", "--log-format", "internal-json"]);
    run::clean(&mut command);
    let mut count = 0_u64;
    let mut reader = Reader::new(live).without_tiles();
    let mut freed = None;
    let outcome = run::follow(command, &live.log, cancel, |line| {
        if let Some((_, rest)) = line.split_once("\"msg\":\"deleting '")
            && let Some((path, _)) = rest.split_once('\'')
        {
            if count == 0 {
                live.step(DELETE, "Deleting what nothing needs");
                live.has_changed(Changed::Store);
            }
            count += 1;
            let mut live = live.lock();
            let size = store.as_ref().map_or(0, |store| store.size_of(path));
            let item = live.item(path, ItemKind::Delete);
            item.end(ItemState::Done);
            item.size = size;
            gone += size;
            live.receive(gone);
            if expected > 0 {
                live.to_receive = expected;
                live.fraction = Some((gone as f64 / expected as f64).min(0.98));
            }
        } else {
            if line.contains("determining live/dead paths") {
                live.line("Everything that is in use", "found");
                live.now("Following everything that is still needed");
            }
            freed = freed.or_else(|| freed_bytes(line));
            reader.line(line);
        }
    })?;
    if !outcome.is_ok() {
        return Err(reader.explain(&outcome, PathBuf::new()).into());
    }
    if count > 0 {
        live.result(format!("{} parts", nixlog::figure(count as usize)));
    }
    let measured = disk().zip(before).map(|(now, before)| now.left.saturating_sub(before.left));
    Ok(freed.or_else(|| freed_bytes(&outcome.stdout)).or(measured).unwrap_or_default())
}

/// "24343 store paths deleted, 12.0 GiB freed", in one form or another.
fn freed_bytes(text: &str) -> Option<u64> {
    let (before, _) = text.split_once(" freed")?;
    let mut words = before.rsplit([' ', ',']).filter(|word| !word.is_empty());
    let unit = words.next()?;
    let number: f64 = words.next()?.parse().ok()?;
    let power = match unit {
        "KiB" => 10,
        "MiB" => 20,
        "GiB" => 30,
        "TiB" => 40,
        _ => 0,
    };
    Some((number * f64::from(power).exp2()) as u64)
}

/// Replaces files with the same content by links to one of them.
pub fn optimise(live: &Live, cancel: &Cancel) -> Result<u64> {
    live.step(LINK, "Looking for files that are there twice");
    let before = disk().context("Cannot read the size of the disk")?;
    let mut command = run::nix(&["store", "optimise", "--verbose", "--log-format", "internal-json"]);
    run::clean(&mut command);
    let mut reader = Reader::new(live).without_tiles();
    let outcome = run::follow(command, &live.log, cancel, |line| {
        if let Some((done, all)) = optimised(line) {
            let mut live = live.lock();
            live.fraction = (all > 0).then(|| done as f64 / all as f64);
            live.counted = (done as usize, all as usize);
        } else if let Some(size) = nixlog::linked(line) {
            {
                let mut live = live.lock();
                let all = live.received + size;
                live.receive(all);
            }
            live.has_changed(Changed::Store);
        } else if let Some(path) =
            line.split_once("optimising path '").and_then(|(_, rest)| rest.split('\'').next())
        {
            let (name, version) = store::split_name(path);
            live.line(name, version);
        }
        reader.line(line);
    })?;
    if !outcome.is_ok() {
        return Err(reader.explain(&outcome, PathBuf::new()).into());
    }
    Ok(disk().map_or(0, |now| now.left.saturating_sub(before.left)))
}

fn optimised(line: &str) -> Option<(u64, u64)> {
    let (_, rest) = line.split_once("\"action\":\"result\",\"fields\":[")?;
    let (fields, end) = rest.split_once(']')?;
    if !end.ends_with("\"type\":105}") {
        return None;
    }
    let mut numbers = fields.split(',').map(|number| number.parse().ok());
    Some((numbers.next()??, numbers.next()??))
}

/// Deletes generations of the system, which needs admin rights.
pub fn delete(numbers: &[u32], live: &Live, cancel: &Cancel, on_ready: impl Fn()) -> Result<()> {
    if numbers.is_empty() {
        return Err(Problem::new("Nothing is selected", "Choose the generations that can go.").into());
    }
    live.step(super::prepare::PASSWORD, "Waiting for the password");
    let numbers: Vec<String> = numbers.iter().map(u32::to_string).collect();
    let mut arguments = vec!["clean"];
    arguments.extend(numbers.iter().map(String::as_str));
    let ready = || {
        live.step(REMOVE, "Removing generations");
        on_ready();
    };
    super::root::run(&arguments, live, cancel, ready, || Ok(())).map(drop)
}

/// Whether Nix already takes care of files that are there twice.
pub fn optimises_itself() -> bool {
    let read = |path: &str| std::fs::read_to_string(Path::new(path)).unwrap_or_default();
    read("/etc/nix/nix.conf").lines().any(|line| {
        line.split_once('=')
            .is_some_and(|(key, value)| key.trim() == "auto-optimise-store" && value.trim() == "true")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_messages() {
        assert_eq!(freed_bytes("12 store paths deleted, 1.50 MiB freed"), Some(1572864));
        assert_eq!(freed_bytes("3 store paths deleted, 2.0 KiB freed (extra)"), Some(2048));
        assert_eq!(freed_bytes("nothing"), None);
        let line = r#"@nix {"action":"result","fields":[5,20,0,0],"id":1,"type":105}"#;
        assert_eq!(optimised(line), Some((5, 20)));
    }

    #[test]
    fn a_disk_has_a_size() {
        assert!(disk().is_none_or(|disk| disk.size >= disk.left));
    }
}
