//! Asks every source for its newest revision. That needs one short question each and downloads nothing.

use std::{
    collections::BTreeMap,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use super::{
    explain::Problem,
    known,
    lock::{Input, Origin},
    place, run,
};

/// Longer than this ago, a check counts as old.
pub const FRESH: i64 = 60 * 60;

/// What the sources said, by their address. Whether that is news depends on what is in use, which changes on its own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    pub time: i64,
    pub newest: BTreeMap<String, String>,
    pub failed: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Current,
    /// There is a newer revision.
    New(String),
    Fixed,
    /// It did not answer, and this is what Git said.
    Failed(String),
    Unknown,
}

/// What all sources say together.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Summary {
    pub new: usize,
    pub current: usize,
    pub silent: usize,
    pub unknown: usize,
}

impl Summary {
    /// "Everything is up to date", but only if every source has said so.
    pub fn title(&self) -> String {
        let sources = |count: usize| if count == 1 { "1 source".into() } else { format!("{count} sources") };
        let is_are = if self.current == 1 { "is" } else { "are" };
        match *self {
            Self { new: 1, .. } => "1 update".into(),
            Self { new: 2.., .. } => format!("{} updates", self.new),
            Self { silent: 0, unknown: 0, .. } => "Everything is up to date".into(),
            Self { silent: 0, current: 0, .. } => "Not checked yet".into(),
            Self { silent: 0, unknown, .. } => {
                format!("{} {is_are} up to date, {unknown} not asked yet", sources(self.current))
            }
            Self { current: 0, .. } => "No source has answered".into(),
            Self { silent, .. } => {
                format!("{} {is_are} up to date, {silent} did not answer", sources(self.current))
            }
        }
    }
}

/// Why a source did not answer.
pub fn reason(name: &str, said: &str) -> Problem {
    Problem::known(said, Some(name)).unwrap_or_else(|| {
        let last = said.lines().next_back().unwrap_or(said);
        Problem::new(format!("{name} did not answer"), "Check again later.").because(known::sentence(last))
    })
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs() as i64)
}

impl Check {
    pub fn recall() -> Self {
        place::recall(&place::cache("check.json")).unwrap_or_default()
    }

    pub fn is_fresh(&self) -> bool {
        (0..FRESH).contains(&(now() - self.time))
    }

    /// Asks all sources at the same time.
    pub fn run<'a>(origins: impl IntoIterator<Item = &'a Origin>) -> Self {
        let mut remotes = BTreeMap::new();
        for origin in origins {
            if let Some((url, branch)) = origin.remote() {
                remotes.insert(key(&url, branch), (url, branch.map(str::to_string)));
            }
        }
        let asked: Vec<_> = remotes
            .into_iter()
            .map(|(key, (url, branch))| (key, thread::spawn(move || ask(&url, branch.as_deref()))))
            .collect();
        let mut check = Self::default();
        for (key, answer) in asked {
            match answer.join() {
                Ok(Ok(revision)) => check.newest.insert(key, revision),
                Ok(Err(error)) => check.failed.insert(key, run::said(&error)),
                Err(_) => check.failed.insert(key, "No answer".into()),
            };
        }
        check.finish(&Self::recall(), now());
        let _ = place::remember(&place::cache("check.json"), &check);
        check
    }

    /// Whoever did not answer now may have said something the last time. Without any answer, that was the last check.
    fn finish(&mut self, last: &Self, now: i64) {
        self.time = if self.has_answers() { now } else { last.time };
        for key in self.failed.keys() {
            if let Some(revision) = last.newest.get(key) {
                self.newest.insert(key.clone(), revision.clone());
            }
        }
    }

    /// Whether anybody has answered.
    pub fn has_answers(&self) -> bool {
        self.newest.keys().any(|key| !self.failed.contains_key(key))
    }

    /// Whether this source did not answer the last time, although something can be known from before.
    pub fn is_silent(&self, origin: &Origin) -> bool {
        origin.remote().is_some_and(|(url, branch)| self.failed.contains_key(&key(&url, branch)))
    }

    pub fn state(&self, origin: &Origin, revision: &str) -> State {
        let Some((url, branch)) = origin.remote() else { return State::Fixed };
        let key = key(&url, branch);
        match (self.newest.get(&key), self.failed.get(&key)) {
            (Some(newest), _) if revision.is_empty() || !newest.starts_with(revision) => {
                State::New(newest.clone())
            }
            (_, Some(said)) => State::Failed(said.clone()),
            (Some(_), None) => State::Current,
            (None, None) => State::Unknown,
        }
    }

    pub fn summary<'a>(&self, inputs: impl IntoIterator<Item = &'a Input>) -> Summary {
        let mut summary = Summary::default();
        for input in inputs {
            match self.state(&input.origin, &input.revision) {
                State::New(_) => summary.new += 1,
                State::Current => summary.current += 1,
                State::Failed(_) => summary.silent += 1,
                State::Unknown => summary.unknown += 1,
                State::Fixed => {}
            }
        }
        summary
    }

    /// The names of the sources that have something new, each with the new revision.
    pub fn news(&self, inputs: &[Input]) -> Vec<(String, String)> {
        inputs
            .iter()
            .filter_map(|input| match self.state(&input.origin, &input.revision) {
                State::New(revision) => Some((input.name.clone(), revision)),
                _ => None,
            })
            .collect()
    }
}

fn key(url: &str, branch: Option<&str>) -> String {
    format!("{url} {}", branch.unwrap_or("HEAD"))
}

/// The newest revision of a branch, or of a tag with that name.
fn ask(url: &str, branch: Option<&str>) -> Result<String> {
    let mut command = std::process::Command::new("git");
    command.args(["-c", "protocol.version=2", "ls-remote", "--", url]);
    match branch {
        None => command.arg("HEAD"),
        Some(name) => command.args([
            format!("refs/heads/{name}"),
            format!("refs/tags/{name}"),
            format!("refs/tags/{name}^{{}}"),
        ]),
    };
    run::clean(&mut command);
    newest(&run::read_within(command, Duration::from_secs(12))?, branch)
}

fn newest(answer: &str, branch: Option<&str>) -> Result<String> {
    let lines: Vec<(&str, &str)> = answer.lines().filter_map(|line| line.split_once('\t')).collect();
    let is = |start: &str, end: &str| {
        lines
            .iter()
            .find(|(_, name)| name.starts_with(start) && name.ends_with(end))
            .map(|(revision, _)| *revision)
    };
    // A tag can be an object of its own that points to the revision.
    match is("HEAD", "").or(is("refs/heads/", "")).or(is("refs/tags/", "^{}")).or(is("refs/tags/", "")) {
        Some(revision) => Ok(revision.to_string()),
        None => bail!("There is no branch called {}", branch.unwrap_or("HEAD")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branches_win_over_tags() {
        assert_eq!(newest("aaa\trefs/tags/v1\nbbb\trefs/tags/v1^{}\n", Some("v1")).unwrap(), "bbb");
        assert_eq!(newest("aaa\trefs/heads/main\nbbb\trefs/tags/main\n", Some("main")).unwrap(), "aaa");
        assert!(newest("", Some("gone")).is_err());
    }

    #[test]
    fn news_depend_on_what_is_in_use() {
        let origin = Origin::from_url("github:a/b/main");
        let mut input =
            Input { name: "b".into(), revision: "old".into(), origin: origin.clone(), ..Default::default() };
        let newest = [("https://github.com/a/b main".to_string(), "new".to_string())].into();
        let check = Check { time: now(), newest, ..Default::default() };
        assert_eq!(check.news(std::slice::from_ref(&input)), [("b".to_string(), "new".to_string())]);
        input.revision = "new".into();
        assert!(check.news(&[input]).is_empty());
        assert!(check.is_fresh());
        assert_eq!(check.state(&Origin::from_url("github:a/c"), ""), State::Unknown);
    }

    #[test]
    fn a_source_that_did_not_answer_is_not_up_to_date() {
        let input = |name: &str| Input {
            name: name.into(),
            revision: "old".into(),
            origin: Origin::from_url(&format!("github:a/{name}/main")),
            ..Input::default()
        };
        let (inputs, key) =
            ([input("b"), input("c")], |name: &str| format!("https://github.com/a/{name} main"));
        let mut last = Check { time: 5, ..Check::default() };
        for name in ["b", "c"] {
            last.newest.insert(key(name), "old".into());
        }
        assert_eq!(last.summary(&inputs).title(), "Everything is up to date");

        let mut check = Check::default();
        check.newest.insert(key("b"), "old".into());
        check.failed.insert(key("c"), "No answer after 12 seconds".into());
        check.finish(&last, 9);
        assert_eq!((check.time, check.has_answers()), (9, true));
        assert_eq!(check.summary(&inputs).title(), "1 source is up to date, 1 did not answer");

        // News that are known already stay news.
        last.newest.insert(key("c"), "new".into());
        check.finish(&last, 9);
        assert_eq!(check.summary(&inputs).title(), "1 update");

        let mut check = Check::default();
        check.failed.insert(key("b"), "?".into());
        check.failed.insert(key("c"), "?".into());
        last.newest.insert(key("c"), "old".into());
        check.finish(&last, 9);
        assert_eq!((check.time, check.has_answers()), (5, false));
        assert_eq!(check.summary(&inputs).title(), "No source has answered");
        assert_eq!(Check::default().summary(&inputs).title(), "Not checked yet");
    }

    #[test]
    fn why_a_source_did_not_answer() {
        let title = |said: &str| reason("tool", said).title;
        assert_eq!(title("No answer after 12 seconds"), "tool did not answer");
        assert_eq!(title("There is no branch called dev"), "The branch dev of tool is gone");
        for (said, wanted) in [
            (
                "remote: Repository not found.\nfatal: repository 'https://github.com/a/tool/' not found",
                "The source tool cannot be read",
            ),
            (
                "fatal: unable to access 'https://codeberg.org/a/tool/': The requested URL returned error: 429",
                "codeberg.org wants a break",
            ),
            (
                "fatal: unable to access 'https://codeberg.org/a/tool/': The requested URL returned error: 502",
                "The server of tool has trouble",
            ),
            (
                "fatal: unable to access 'https://codeberg.org/a/tool/': Failed to connect to codeberg.org port 443 after 9 ms: Couldn't connect to server",
                "codeberg.org does not answer",
            ),
            (
                "ssh: Could not resolve hostname git.example.org: Name or service not known\nfatal: Could not read from remote repository.",
                "git.example.org cannot be found",
            ),
            (
                "git@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.",
                "The source tool did not let this computer in",
            ),
        ] {
            let problem = reason("tool", said);
            assert_eq!(problem.title, wanted, "{said}");
            assert!(!problem.reason.is_empty() && !problem.advice.is_empty());
        }
    }
}
