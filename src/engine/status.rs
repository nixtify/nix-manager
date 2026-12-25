//! What a bar or a script wants to know, from what is known already. One line, no window, no network.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    check::{Check, State},
    explain::Problem,
    generations,
    history::{History, Record},
    lock::{self, Input},
    place::{self, Place},
    prepare::Prepared,
    profiles,
    storage::Usage,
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
    /// The last job that did not work, until somebody has seen that.
    failed: Option<Failed>,
    /// Sources that did not answer, so nobody knows whether they have something new.
    silent: Vec<String>,
    /// Why nobody knows which sources there are.
    problem: Option<String>,
}

#[derive(Debug, PartialEq, Serialize)]
struct Failed {
    /// What the job was for, such as "Updating 2 sources".
    job: String,
    title: String,
    reason: String,
    changed: String,
    /// Seconds since 1970.
    time: i64,
}

impl Failed {
    fn read(history: &History) -> Option<Self> {
        let record = history.missed().into_iter().find(Record::is_failure)?;
        let problem = record.problem.unwrap_or_default();
        Some(Self {
            job: record.subject.title,
            title: problem.title,
            reason: problem.reason,
            changed: record.changed.map(|changed| changed.sentence().into()).unwrap_or_default(),
            time: record.ended,
        })
    }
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
        let (inputs, problem) = match watched(settings) {
            Ok(inputs) => (inputs, None),
            Err(problem) => (Vec::new(), Some(problem.title)),
        };
        let check = Check::recall();
        let is_silent =
            |input: &&Input| matches!(check.state(&input.origin, &input.revision), State::Failed(_));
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
            failed: Failed::read(&History::open()),
            silent: inputs.iter().filter(is_silent).map(|input| input.name.clone()).collect(),
            problem,
        }
    }

    pub fn line(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// The sources of the configuration, without those that somebody does not want to hear about.
fn watched(settings: &Settings) -> Result<Vec<Input>, Problem> {
    let place = Place::find(&settings.configuration.folder, &settings.configuration.host);
    let mut inputs = place.map_or(Ok(Vec::new()), |place| lock::read(&place.lock()))?;
    inputs.retain(|input| !settings.updates.ignored.contains(&input.name));
    Ok(inputs)
}

/// Asks all sources, as the button in the window does. Says whether anybody answered.
pub fn check(settings: &Settings) -> bool {
    let inputs = watched(settings).unwrap_or_default();
    let programs = profiles::read();
    let origins = inputs.iter().map(|input| &input.origin).chain(programs.iter().map(|one| &one.origin));
    Check::run(origins).has_answers()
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
    use crate::util::Scratch;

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
            r#"{"updates":1,"sources":["nixpkgs"],"packages":null,"checked":null,"waiting":false,"restart":false,"generation":null,"store":null,"failed":null,"silent":[],"problem":null}"#
        );
    }

    #[test]
    fn a_failure_is_told_until_somebody_has_seen_it() {
        let scratch = Scratch::new("status");
        let history = History::at(scratch.0.clone());
        assert_eq!(Failed::read(&history), None);
        std::fs::create_dir_all(scratch.0.join("1")).unwrap();
        let record = r#"{"title":"Updating 2 sources","end":"Failed","ended":7,"changed":"Nothing",
            "problem":{"title":"vlc does not build","reason":"It broke."}}"#;
        std::fs::write(scratch.0.join("1/record.json"), record).unwrap();
        let failed = Failed::read(&history).unwrap();
        assert_eq!((&failed.title[..], &failed.changed[..]), ("vlc does not build", "Nothing was changed."));
        history.see(1).unwrap();
        assert_eq!(Failed::read(&history), None);
    }
}
