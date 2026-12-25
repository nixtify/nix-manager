//! Everything that the program knows about NixOS. Nothing in here knows about windows.

// The page about performance, which follows, needs all of this.
#[allow(dead_code)]
pub mod battery;
pub mod check;
// The page about performance, which follows, needs all of this.
#[allow(dead_code)]
pub mod clients;
pub mod commits;
// The page about performance, which follows, needs all of this.
#[allow(dead_code)]
pub mod ending;
pub mod explain;
pub mod facts;
pub mod generations;
// The page about performance, which follows, needs all of this.
#[allow(dead_code)]
pub mod gpu;
// The page about performance, which follows, needs all of this.
#[allow(dead_code)]
pub mod groups;
pub mod index;
// The page about performance, which follows, needs all of this.
#[allow(dead_code)]
pub mod kernel;
pub mod live;
pub mod lock;
// The page about performance, which follows, needs all of this.
#[allow(dead_code)]
pub mod memory;
pub mod nixlog;
// The page about performance, which follows, needs all of this.
#[allow(dead_code)]
pub mod nvml;
// The page about performance, which follows, needs all of this.
#[allow(dead_code)]
pub mod origin;
pub mod place;
pub mod prepare;
pub mod preview;
// The page about performance, which follows, needs all of this.
#[allow(dead_code)]
pub mod processes;
// The page about performance, which follows, needs all of this.
#[allow(dead_code)]
pub mod processor;
pub mod profiles;
// The page about performance, which follows, needs all of this.
#[allow(dead_code)]
pub mod program;
pub mod pull;
pub mod root;
pub mod run;
pub mod splash;
pub mod status;
pub mod storage;
pub mod store;
pub mod switches;
// The page about performance, which follows, needs all of this.
#[allow(dead_code)]
pub mod traffic;
pub mod vitals;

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
        let names =
            |words| index.search(words, 8).iter().map(|one| one.attribute.to_string()).collect::<Vec<_>>();
        for words in ["firefox", "video player", "python", "code editor", "steam"] {
            eprintln!("{words}: {:?}", names(words));
        }
        time("searches");
        let (store, usage) = storage::Store::read(&list).unwrap();
        time(&format!("storage {usage:?}"));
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
        let prepared = prepare::prepare(&order, &live, &cancel).unwrap();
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
}
