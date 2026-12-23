//! What a bar or a script wants to know, from what is known already. One line, no window, no network.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    check::Check, generations, lock, place, place::Place, prepare::Prepared, profiles, storage::Usage,
};
use crate::config::Settings;

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Status {
    /// How many sources have something new, and their names.
    updates: usize,
    sources: Vec<String>,
    /// How many packages that changes. Unknown until the window has worked it out.
    packages: Option<usize>,
    /// When the sources were asked for the last time, in seconds since 1970.
    checked: Option<i64>,
    /// A new system is built and waits.
    waiting: bool,
    /// The running system needs a restart to take effect.
    restart: bool,
    generation: Option<u32>,
    /// Bytes of the store, as they were when the window last looked.
    store: Option<u64>,
}

/// The number of packages in an update, and which update that was.
#[derive(Default, Serialize, Deserialize)]
struct Counted {
    updates: BTreeMap<String, String>,
    packages: usize,
}

const COUNTED: &str = "counted.json";

/// Keeps the number of packages for later, because it takes a while to find out.
pub fn remember(updates: &BTreeMap<String, String>, packages: usize) {
    let _ = place::remember(&place::cache(COUNTED), &Counted { updates: updates.clone(), packages });
}

impl Status {
    pub fn read(settings: &Settings) -> Self {
        let inputs = watched(settings);
        let check = Check::recall();
        let news: BTreeMap<String, String> = check.news(&inputs).into_iter().collect();
        let counted: Option<Counted> = place::recall(&place::cache(COUNTED));
        let usage: Option<Usage> = place::recall(&place::cache("usage.json"));
        let running = generations::system().into_iter().find(|one| one.is_running);
        Self {
            updates: news.len(),
            packages: packages(&news, counted),
            sources: news.into_keys().collect(),
            checked: (check.time > 0).then_some(check.time),
            waiting: Prepared::recall().is_some_and(|prepared| !prepared.is_same),
            restart: generations::needs_restart(generations::RUNNING),
            generation: running.map(|one| one.number),
            store: usage.map(|usage| usage.total).filter(|total| *total > 0),
        }
    }

    pub fn line(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// The sources of the configuration, without those that somebody does not want to hear about.
fn watched(settings: &Settings) -> Vec<lock::Input> {
    let place = Place::find(&settings.configuration.folder, &settings.configuration.host);
    let mut inputs = place.and_then(|place| lock::read(&place.lock()).ok()).unwrap_or_default();
    inputs.retain(|input| !settings.updates.ignored.contains(&input.name));
    inputs
}

/// Asks all sources, as the button in the window does. Says whether anybody answered.
pub fn check(settings: &Settings) -> bool {
    let inputs = watched(settings);
    let programs = profiles::read();
    let origins = inputs.iter().map(|input| &input.origin).chain(programs.iter().map(|one| &one.origin));
    !Check::run(origins).newest.is_empty()
}

fn packages(news: &BTreeMap<String, String>, counted: Option<Counted>) -> Option<usize> {
    match counted {
        _ if news.is_empty() => Some(0),
        // The number of another update would be wrong.
        Some(counted) if counted.updates == *news => Some(counted.packages),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_only_counts_for_its_own_update() {
        let news = |revision: &str| BTreeMap::from([("nixpkgs".to_string(), revision.to_string())]);
        let counted = |revision: &str| Some(Counted { updates: news(revision), packages: 7 });
        assert_eq!(packages(&news("a"), counted("a")), Some(7));
        assert_eq!(packages(&news("b"), counted("a")), None);
        assert_eq!(packages(&BTreeMap::new(), counted("a")), Some(0));
        assert_eq!(packages(&news("a"), None), None);
    }

    #[test]
    fn it_is_one_line() {
        let status = Status { updates: 1, sources: vec!["nixpkgs".into()], ..Status::default() };
        assert_eq!(
            status.line(),
            r#"{"updates":1,"sources":["nixpkgs"],"packages":null,"checked":null,"waiting":false,"restart":false,"generation":null,"store":null}"#
        );
    }
}
