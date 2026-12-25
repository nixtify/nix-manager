//! What happened in a source since the revision that is in use. GitHub tells that to everybody, but only sixty times in
//! an hour, so it is asked late and every answer is kept.

use std::{collections::BTreeMap, process::Command, time::Duration};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::{
    check::now,
    explain::Problem,
    lock::{Origin, is_revision},
    place,
    pull::Commit,
    run,
};

/// How many commits are asked for. Merges are among them and often say the same as what they merge.
const ASKED: usize = 20;
/// How many of them are worth keeping.
const KEPT: usize = 8;
const TWO_WEEKS: i64 = 14 * 24 * 60 * 60;

/// The way from one revision to another.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Way {
    /// When GitHub said so.
    time: i64,
    /// All commits in between.
    pub count: usize,
    /// The last few of them, newest first.
    pub newest: Vec<Commit>,
}

#[derive(Deserialize)]
struct Answer {
    total_commits: usize,
    #[serde(default)]
    commits: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    sha: String,
    commit: Words,
}

#[derive(Deserialize)]
struct Words {
    message: String,
    author: Option<Person>,
    committer: Option<Person>,
}

#[derive(Deserialize)]
struct Person {
    #[serde(default)]
    name: String,
    #[serde(default)]
    date: String,
}

impl Way {
    /// The way between two revisions never changes, so one that was found before is as good as a new one.
    pub fn find(origin: &Origin, old: &str, new: &str) -> Result<Self> {
        let Some((owner, repo)) = origin.github() else {
            bail!(Problem::new("Only sources on GitHub tell what is new", ""));
        };
        if !is_revision(old) || !is_revision(new) {
            bail!(Problem::new("It is not known which revision is in use", ""));
        }
        let file = place::cache("commits.json");
        let mut known: BTreeMap<String, Self> = place::recall(&file).unwrap_or_default();
        let key = format!("{owner}/{repo} {old} {new}");
        if let Some(way) = known.get(&key) {
            return Ok(way.clone());
        }
        let page = |size: usize, number: usize| {
            ask(&format!(
                "https://api.github.com/repos/{owner}/{repo}/compare/{old}...{new}?per_page={size}&page={number}"
            ))
        };
        // The first page also brings every changed file. The second one only says how many commits there are.
        let count = page(1, 2)?.total_commits;
        let mut way = Self { time: now(), count, ..Self::default() };
        if count > 0 {
            let (size, last) = last_page(count);
            way.newest = newest(page(size, last)?.commits);
        }
        known.retain(|_, way| (0..TWO_WEEKS).contains(&(now() - way.time)));
        known.insert(key, way.clone());
        let _ = place::remember(&file, &known);
        Ok(way)
    }
}

fn ask(url: &str) -> Result<Answer> {
    let mut command = Command::new("curl");
    command.args(["--silent", "--show-error", "--fail", "--location", "--proto", "=https", "--compressed"]);
    command.args(["--header", "Accept: application/vnd.github+json", "--connect-timeout", "10", "--", url]);
    run::clean(&mut command);
    let text = run::read_within(command, Duration::from_secs(25)).map_err(|error| {
        let words = error.to_string();
        let is = |code: &str| words.contains(&format!("error: {code}"));
        if is("403") || is("429") {
            Problem::new("GitHub tells no more for now", "Open this again later.")
                .because("It answers sixty questions in an hour.")
        } else if is("404") {
            Problem::new("GitHub does not show this source to everybody", "")
        } else {
            Problem::new("GitHub does not answer right now", "Open this again later.")
        }
    })?;
    serde_json::from_str(&text).context("GitHub answered in a way that is not known yet")
}

/// Size and number of the last page, so that enough commits are on it. The newest ones come last.
fn last_page(count: usize) -> (usize, usize) {
    let on_last = |size: usize| (count - 1) % size + 1;
    let size = (ASKED..=100).find(|size| on_last(*size) >= ASKED.min(count)).unwrap_or(100);
    (size, count.div_ceil(size))
}

fn newest(entries: Vec<Entry>) -> Vec<Commit> {
    let mut found: Vec<Commit> = Vec::new();
    for entry in entries.into_iter().rev() {
        let title = title(&entry.commit.message);
        if found.iter().any(|one| one.title == title) {
            continue;
        }
        let date = entry.commit.committer.as_ref().or(entry.commit.author.as_ref()).map(|one| &*one.date);
        found.push(Commit {
            id: entry.sha.chars().take(7).collect(),
            title: title.to_string(),
            time: date.and_then(seconds).unwrap_or_default(),
            author: entry.commit.author.map(|one| one.name).unwrap_or_default(),
        });
    }
    found.truncate(KEPT);
    found
}

/// The first line. "Merge pull request #1 from somebody" says nothing, but the title of the request stands below it.
fn title(message: &str) -> &str {
    let mut lines = message.lines().map(str::trim).filter(|line| !line.is_empty());
    let first = lines.next().unwrap_or_default();
    if first.starts_with("Merge pull request") { lines.next().unwrap_or(first) } else { first }
}

/// "2026-12-20T10:11:12Z" in seconds since 1970.
fn seconds(date: &str) -> Option<i64> {
    let part = |range: std::ops::Range<usize>| date.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (part(0..4)?, part(5..7)?, part(8..10)?);
    // Years that begin in March have their odd day at the end.
    let (year, month) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + day - 719_469;
    Some(((days * 24 + part(11..13)?) * 60 + part(14..16)?) * 60 + part(17..19)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(seconds("2024-02-29T12:30:05Z"), Some(1_709_209_805));
        assert_eq!(seconds("2026-12-31T23:59:59Z"), Some(1_798_761_599));
        assert_eq!(seconds("soon"), None);
    }

    #[test]
    fn enough_commits_on_the_last_page() {
        assert_eq!(last_page(3), (20, 1));
        for count in [1, 19, 20, 21, 41, 99, 101, 250, 1234, 9999] {
            let (size, last) = last_page(count);
            let there = count - size * (last - 1);
            assert!(there >= ASKED.min(count) && there <= size && size <= 100, "{count}");
        }
    }

    #[test]
    fn merges_are_called_what_they_bring() {
        let text = r#"{ "total_commits": 3, "files": [], "commits": [
            { "sha": "aaaaaaaaaa", "commit": { "message": "one: 1 -> 2\n\nWhy", "author": { "name": "A", "date": "2026-12-20T10:00:00Z" } } },
            { "sha": "bbbbbbbbbb", "commit": { "message": "two: fix", "author": null } },
            { "sha": "cccccccccc", "commit": { "message": "Merge pull request #7 from a/b\n\none: 1 -> 2" } }
        ] }"#;
        let answer: Answer = serde_json::from_str(text).unwrap();
        let list = newest(answer.commits);
        let list: Vec<_> = list.iter().map(|one| (one.id.as_str(), one.title.as_str())).collect();
        assert_eq!(list, [("ccccccc", "one: 1 -> 2"), ("bbbbbbb", "two: fix")]);
    }
}
