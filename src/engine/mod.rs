//! Everything that the program knows about NixOS. Nothing in here knows about windows.

use std::sync::OnceLock;

pub mod ahead;
pub mod battery;
mod blame;
pub mod changed;
pub mod check;
pub mod clients;
pub mod commits;
pub mod course;
pub mod details;
pub mod dots;
pub mod draft;
pub mod edit;
pub mod explain;
pub mod facts;
pub mod generations;
pub mod gpu;
pub mod groups;
pub mod heat;
pub mod history;
pub mod index;
pub mod kernel;
pub mod known;
pub mod linediff;
pub mod links;
pub mod listfile;
pub mod lists;
pub mod live;
pub mod lock;
pub mod login;
pub mod marked;
pub mod memory;
pub mod modules;
pub mod nixlog;
pub mod nvml;
pub mod origin;
pub mod parts;
pub mod past;
pub mod performance;
pub mod pictures;
pub mod place;
pub mod prepare;
pub mod preview;
pub mod processes;
pub mod processor;
pub mod profiles;
pub mod program;
pub mod pull;
pub mod reading;
mod reasons;
pub mod recorder;
pub mod redact;
pub mod report;
pub mod root;
mod rules;
pub mod run;
pub mod signals;
mod silence;
pub mod splash;
pub mod status;
pub mod storage;
pub mod store;
pub mod switches;
pub mod switchfile;
mod syntax;
pub mod traffic;
pub mod turn;
pub mod usage;
pub mod vitals;
pub mod weight;
pub mod without;

/// Puts in order what was in the middle of something when the program or the computer stopped. That happens once and
/// before a job can begin, and everybody who asks waits for it. The answer is what could not be put in order.
pub fn pick_up() -> Option<&'static str> {
    static LEFT: OnceLock<Option<String>> = OnceLock::new();
    let left = LEFT.get_or_init(|| {
        // What somebody else is in the middle of is not left behind.
        let _turn = turn::Turn::take()?;
        let result = prepare::clean_up();
        history::History::open().settle();
        result.err().map(|error| format!("Files of the configuration could not be put back: {error:#}"))
    });
    left.as_deref()
}

/// Runs against a real Nix. Set `NIX_MANAGER_DEMO` to the folder of a configuration whose host is `demo`, and run
/// `cargo test -- --ignored`.
#[cfg(test)]
mod real {
    use std::{collections::BTreeMap, time::Instant};

    use super::*;
    use crate::util::Cancel;

    fn place() -> place::Place {
        place::Place::find(&std::env::var("NIX_MANAGER_DEMO").unwrap(), "demo").unwrap()
    }

    #[test]
    #[ignore = "needs Nix and a configuration"]
    fn reading() {
        let start = Instant::now();
        let time = |what: &str| eprintln!("{:>6} ms {what}", start.elapsed().as_millis());
        let place = place();
        let list = generations::system();
        time(&format!("generations {list:#?}"));
        let inputs = lock::read(&place.lock()).unwrap();
        let check = check::Check::run(inputs.iter().map(|input| &input.origin));
        time(&format!("check {check:?}"));
        eprintln!("{:?}", check.news(&inputs));
        let installed = preview::installed().unwrap();
        time(&format!("{} packages, {} chosen", installed.0.len(), installed.1.len()));
        let updates = BTreeMap::from([("nixpkgs".to_string(), "x".to_string())]);
        let guess = preview::guess(&installed, &inputs, &updates).unwrap();
        time(&format!("guess {}", guess.changes.list.len()));
        for one in guess.changes.list.iter().take(12) {
            eprintln!("    {} {} -> {}", one.name, one.before, one.after);
        }
        let index = index::Index::recall("nixos-unstable").unwrap();
        let names = |words| {
            let found = index.find(words);
            found.iter().take(8).map(|one| one.entry().attribute.to_string()).collect::<Vec<_>>()
        };
        for words in ["firefox", "video player", "python", "code editor", "steam"] {
            eprintln!("{words}: {:?}", names(words));
        }
        time("searches");
        let store = usage::Store::read(&list).unwrap();
        time("storage");
        let usage = store.usage();
        let parts = usage::Part::ALL.map(|part| (part, usage.of(part)));
        time(&format!("{} is {parts:?} and {:?}", usage.total, usage.holders));
        assert_eq!(parts.iter().map(|(_, size)| size).sum::<u64>(), usage.total);
        eprintln!("without 1 and 2: {}", store.freed(&|number| number < 3));
        time("freed");
    }

    #[test]
    #[ignore = "needs Nix and a configuration"]
    fn preparing() {
        let place = place();
        let before = std::fs::read_to_string(place.lock()).unwrap();
        let revision = std::env::var("NIX_MANAGER_REVISION").unwrap();
        let updates = BTreeMap::from([("nixpkgs".to_string(), revision)]);
        let (live, cancel) = (live::Live::new(&prepare::STEPS), Cancel::default());
        let order = prepare::Order { place: place.clone(), updates: updates.clone(), ..Default::default() };
        let start = Instant::now();
        let prepared = prepare::prepare(&order, &|_| true, &live, &cancel).unwrap();
        for step in &live.lock().steps {
            eprintln!("{} {:?} {:?}", step.name, step.state, step.time());
        }
        eprintln!("{:?} {} restart {}", start.elapsed(), prepared.system, prepared.needs_restart);
        for one in prepared.changes.list.iter().take(20) {
            eprintln!("    {:?} {} {} -> {} {}", one.kind, one.name, one.before, one.after, one.growth);
        }
        assert!(prepared.is_current());
        assert_eq!(std::fs::read_to_string(place.lock()).unwrap(), before);
        let start = Instant::now();
        let installed = preview::installed().unwrap();
        let exact = preview::exact(&place, &installed, &updates, &live, &cancel).unwrap();
        eprintln!("exact {:?} {:?} {}", start.elapsed(), exact.exact, exact.changes.list.len());
        prepared.discard().unwrap();
        assert!(prepare::Prepared::recall().is_none());
    }

    #[test]
    #[ignore = "needs Nix and a configuration with a switch that ends with virtualisation.enable"]
    fn a_system_that_waits() {
        let place = place();
        let find = || {
            let list = switches::Switches::find(&place).list;
            list.into_iter().find(|one| one.key.ends_with("virtualisation.enable")).unwrap()
        };
        let virtualisation = |value| switches::Values::from([(find().key, value)]);
        let prepare = |switches| {
            let mut order = prepare::Order { place: place.clone(), switches, ..Default::default() };
            if let Some(waiting) = prepare::Prepared::recall() {
                order.include(&waiting);
            }
            prepare::prepare(&order, &|_| true, &live::Live::new(&prepare::STEPS), &Cancel::default())
        };
        let read = || find().value;
        let before = read();
        let switches::Value::Switch(is_on) = before else { panic!("{before:?}") };
        let changed = switches::Value::Switch(!is_on);
        let waiting = prepare(virtualisation(changed.clone())).unwrap();
        assert_eq!(read(), changed);

        // A new one that does not work leaves it alone.
        prepare(switches::Values::from([("nothing".into(), changed.clone())])).unwrap_err();
        assert_eq!((prepare::Prepared::recall().as_ref(), read()), (Some(&waiting), changed.clone()));
        assert!(waiting.is_current());

        // One that works takes its place, with what it had changed.
        let next = prepare(switches::Values::new()).unwrap();
        assert_eq!((&next.switches, read()), (&virtualisation(changed.clone()), changed));
        next.discard().unwrap();
        assert_eq!((prepare::Prepared::recall(), read()), (None, before));
    }

    #[test]
    #[ignore = "needs Nix and a configuration with a list in which one program does not work"]
    fn a_program_that_stops_everything() {
        let place = place();
        let prepare = |task: &history::Task| {
            let history::Task::Prepare { programs, .. } = task else { unreachable!() };
            let order =
                prepare::Order { place: place.clone(), programs: programs.clone(), ..Default::default() };
            let (live, start) = (live::Live::new(&prepare::STEPS), Instant::now());
            let result = prepare::prepare(&order, &|_| true, &live, &Cancel::default());
            eprintln!("{:?}, at the end: {}", start.elapsed(), live.lock().now);
            result
        };
        let read = || {
            let text = |name: &String| std::fs::read_to_string(place.folder.join(name)).unwrap();
            place.nix_files().iter().map(text).collect::<Vec<_>>()
        };
        let before = read();
        let (updates, switches) = Default::default();
        let task = history::Task::Prepare { updates, switches, programs: Vec::new(), despite: Vec::new() };
        let problem = explain::Problem::of(&prepare(&task).unwrap_err());
        eprintln!("{problem:#?}");
        let lists = lists::Home::find(&place);
        let detour = without::Detour::of(&problem, &task, lists.lists().unwrap()).unwrap();
        eprintln!("{} {:?}", detour.text(), detour.programs);
        assert_eq!(read(), before);
        let prepared = prepare(&detour.task).unwrap();
        assert_ne!(read(), before);
        prepared.discard().unwrap();
        assert_eq!(read(), before);
    }

    #[test]
    #[ignore = "needs Nix, a configuration and the network"]
    fn one_program() {
        let start = Instant::now();
        let time = |what: &str| eprintln!("{:>6} ms {what}", start.elapsed().as_millis());
        let place = place();
        let index = index::Index::update("nixos-unstable").unwrap();
        time("index");
        let searches = Instant::now();
        for words in ["firefox", "video player", "python", "code editor", "steam"] {
            index.find(words);
        }
        eprintln!("{:?} for one search", searches.elapsed() / 5);
        for name in ["mpv", "steam", "python314Packages.black", "inter"] {
            let details = details::Details::read("nixos-unstable", name);
            let cautions =
                details.as_ref().zip(index.get(name)).map(|(details, entry)| details.cautions(&entry));
            time(&format!("{name} {details:#?} {cautions:?}"));
        }
        for name in ["mpv", "mpv", "vscode"] {
            let weight = weight::Weight::ask(&place, name, name != "vscode", &Cancel::default());
            time(&format!("{name} {weight:?}"));
        }
        assert!(weight::Weight::recall(&place, "mpv").is_some());
        for name in ["firefox", "nano", "glibc", "nothing"] {
            time(&format!("{name} {:?}", store::reason(generations::RUNNING, name).unwrap()));
        }
        time(&format!("{:?}", lists::Home::find(&place)));
    }
}
