//! Puts together what belongs together. A browser has a process for every page, and nobody wants to see fifty of them.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use super::{
    origin::Origin,
    processes::{Process, Usage},
    program::Program,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub name: String,
    /// Together with the user, this is the same in every look.
    pub family: Arc<str>,
    pub user: Arc<str>,
    pub is_own: bool,
    pub is_kernel: bool,
    /// By their numbers, so the first one is usually the one that has started the others.
    pub processes: Vec<Process>,
    /// Of all of them together.
    pub usage: Usage,
    /// What it is and where it comes from. If some of them are old, this is one of those.
    pub program: Arc<Program>,
    pub origin: Origin,
    /// When the first of them started, in seconds since 1970.
    pub started: i64,
}

impl Group {
    /// Whether all of it stands still because somebody wanted that.
    pub fn is_halted(&self) -> bool {
        !self.processes.is_empty() && self.processes.iter().all(|process| process.is_halted)
    }
}

/// `processes` are in the order of their numbers. The groups are in the order of their names.
pub fn groups(processes: Vec<Process>) -> Vec<Group> {
    let places: HashMap<u32, usize> =
        processes.iter().enumerate().map(|(place, process)| (process.id.number, place)).collect();
    let families: Vec<Arc<str>> = processes.iter().map(|one| family(one, &processes, &places)).collect();
    let mut found: HashMap<(Arc<str>, Arc<str>), Group> = HashMap::new();
    for (process, family) in processes.into_iter().zip(families) {
        let group = found.entry((family.clone(), process.user.clone())).or_insert_with(|| Group {
            family,
            user: process.user.clone(),
            is_own: process.is_own,
            is_kernel: process.is_kernel,
            program: process.program.clone(),
            origin: process.origin.clone(),
            started: process.started,
            ..Group::default()
        });
        group.usage = group.usage.plus(process.usage);
        group.started = group.started.min(process.started);
        if weight(&process.origin) > weight(&group.origin) {
            (group.program, group.origin) = (process.program.clone(), process.origin.clone());
        }
        group.processes.push(process);
    }
    let mut groups: Vec<Group> = found.into_values().collect();
    for group in &mut groups {
        let names: HashSet<&str> =
            group.processes.iter().map(|process| process.program.name.as_str()).collect();
        // One program alone keeps its own name. The kernel has none.
        let name = names.iter().next().filter(|_| names.len() == 1 && !group.is_kernel);
        group.name = name.map_or(&*group.family, |name| *name).to_string();
    }
    groups.sort_by(|one, other| (&one.name, &one.user).cmp(&(&other.name, &other.user)));
    groups
}

/// A process of which only the language is known was started by a program in the same language, and belongs to that.
fn family(process: &Process, all: &[Process], places: &HashMap<u32, usize>) -> Arc<str> {
    let mut one = process;
    // Not without an end: the numbers of parents can be a few seconds old.
    for _ in 0..32 {
        let parent = places
            .get(&one.parent)
            .map(|&place| &all[place])
            .filter(|parent| parent.user == one.user && parent.program.language == one.program.language);
        match parent {
            Some(parent) if one.program.is_nameless() => one = parent,
            _ => break,
        }
    }
    one.program.family.clone()
}

/// What matters most about a group.
fn weight(origin: &Origin) -> u8 {
    match origin {
        Origin::Unknown => 0,
        Origin::Outside => 1,
        Origin::Elsewhere => 2,
        Origin::Current => 3,
        Origin::Rebuilt => 4,
        Origin::Old { .. } => 5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::processes::Id;

    fn process(number: u32, parent: u32, name: &str, file: &str, line: &str) -> Process {
        let arguments: Vec<&str> = line.split(' ').collect();
        let user = if number < 100 { "root" } else { "demo" };
        Process {
            id: Id { number, start: 1 },
            parent,
            user: user.into(),
            is_own: number >= 100,
            program: Program::of(name, Some(file), &arguments).into(),
            started: i64::from(number),
            usage: Usage { processor: 0.1, memory: 10, threads: 2, ..Usage::default() },
            ..Process::default()
        }
    }

    fn seen(processes: Vec<Process>) -> Vec<(String, String, Vec<u32>)> {
        let numbers = |group: &Group| group.processes.iter().map(|process| process.id.number).collect();
        let groups = groups(processes);
        groups.iter().map(|group| (group.name.clone(), group.user.to_string(), numbers(group))).collect()
    }

    fn is(name: &str, user: &str, numbers: &[u32]) -> (String, String, Vec<u32>) {
        (name.into(), user.into(), numbers.to_vec())
    }

    #[test]
    fn all_of_a_browser() {
        let folder = "/nix/store/00qyr7b83jxs7chgnazgzlncj36812jr-firefox-unwrapped-151.0.2/lib/firefox";
        let (browser, helper) = (format!("{folder}/firefox"), format!("{folder}/crashhelper"));
        let page = |number: u32, name: &str| {
            process(number, 110, name, &browser, &format!("{browser} -contentproc"))
        };
        let mut list = vec![
            process(10, 1, "firefox", "/usr/bin/firefox", "firefox"),
            process(110, 1, "firefox", &browser, "firefox"),
            process(111, 110, "crashhelper", &helper, "crashhelper"),
            page(112, "Isolated Web Co"),
            page(113, "WebExtensions"),
        ];
        list[3].usage.graphics = Some(0.7);
        list[4].usage.graphics = Some(0.6);
        list[4].origin = Origin::Old { now: "152.0".into() };
        list[1].origin = Origin::Current;
        assert_eq!(
            seen(list.clone()),
            [is("firefox", "demo", &[110, 111, 112, 113]), is("firefox", "root", &[10])]
        );
        let group = groups(list).remove(0);
        assert_eq!((group.usage.memory, group.usage.threads, group.usage.graphics), (40, 8, Some(1.0)));
        assert_eq!((group.started, group.origin), (110, Origin::Old { now: "152.0".into() }));
    }

    #[test]
    fn programs_with_the_same_language() {
        let electron = "/nix/store/00qyr7b83jxs7chgnazgzlncj36812jr-electron-39.1/libexec/electron/electron";
        let store = "/nix/store/11qyr7b83jxs7chgnazgzlncj36812jr";
        let bash = "/run/current-system/sw/bin/bash";
        let list = vec![
            process(100, 1, "electron", electron, &format!("electron {store}-vesktop-1.6/opt/app.asar")),
            process(101, 100, "electron", electron, "electron --type=zygote"),
            process(102, 101, "electron", electron, "electron --type=renderer"),
            process(200, 1, "electron", electron, &format!("electron {store}-obsidian-1.9/share/app.asar")),
            process(201, 200, "electron", electron, "electron --type=gpu-process"),
            process(300, 1, "bash", bash, "-bash"),
            process(301, 300, "bash", bash, "bash ./build.sh"),
            process(302, 301, "bash", bash, "bash -c true"),
            process(303, 302, "sleep", "/bin/coreutils", "sleep 1"),
        ];
        let wanted = [
            is("bash", "demo", &[300]),
            is("build", "demo", &[301, 302]),
            is("obsidian", "demo", &[200, 201]),
            is("sleep", "demo", &[303]),
            is("vesktop", "demo", &[100, 101, 102]),
        ];
        assert_eq!(seen(list), wanted);
        // Parents that point at each other do not keep anybody busy.
        let circle = |number: u32, parent: u32| process(number, parent, "bash", bash, "bash");
        assert_eq!(seen(vec![circle(100, 101), circle(101, 100)]), [is("bash", "demo", &[100, 101])]);
    }
}
