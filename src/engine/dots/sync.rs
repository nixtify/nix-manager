//! Brings both sides together: gets what is new, sends what changed here, or both.
//!
//! `dots sync` does that as well, but it also puts changes away that have nothing to do with it, sends commits without
//! saying so, and gives up at the first conflict. Here, a merge is worked out without a look at the files, and nothing
//! moves before it is clear that everything fits. Commits are never rewritten.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{
    CONFIG, Done, Dots, MOST_BYTES, Need,
    changes::{self, Change},
    copies::{Copies, now},
    git::{Branch, Entry, Loose, Merged, Pushed, Repo, halves, parts, path},
    trouble,
};
use crate::{
    engine::{explain::Problem, live::Live},
    util::{Cancel, Cancelled},
};

const ASK: &str = "Ask";
const JOIN: &str = "Bring together";
const SEND: &str = "Send";
pub const GET_STEPS: [(&str, &str); 2] = [(ASK, "search"), (JOIN, "compare")];
pub const SEND_STEPS: [(&str, &str); 3] = [(ASK, "search"), (JOIN, "compare"), (SEND, "up")];

/// How often somebody else may be faster.
const TRIES: usize = 4;
/// How many of the commits that come in are looked at to find out who made them.
const RECENT: usize = 500;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    /// Files here change, and nothing is sent.
    Get,
    /// Only the server changes, and no file here.
    Send,
    #[default]
    Both,
}

/// Which version of a file stays if both sides have changed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Winner {
    Mine,
    Theirs,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Exchange {
    pub direction: Direction,
    /// The commits that have nothing to do with the dots and may be sent all the same, by their `id`.
    pub agreed: Vec<String>,
    /// The version that stays, for each file of `Traffic::conflicts`. A name can be something that is no text.
    pub winners: Vec<(OsString, Winner)>,
    /// `Traffic::there` from when these were chosen. If the others have changed one of the files since, that is a new
    /// question.
    pub seen: Option<String>,
}

/// What is different here from the server, and what does not fit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Traffic {
    /// Changes that the others do not have. They can be in a commit already.
    pub unsent: Vec<Change>,
    /// Changes that are not here yet.
    pub waiting: Vec<Change>,
    /// Files that have nothing to do with the dots, but come with them, because they are in the same commits.
    pub along: Vec<PathBuf>,
    /// The last commit on the server.
    pub there: Option<String>,
    /// Files that were changed on both sides in a way that does not fit together. Each is in both lists above.
    pub conflicts: Vec<PathBuf>,
    /// All commits that would be sent, the newest first. Those that are foreign need a yes.
    pub outgoing: Vec<Entry>,
    /// Changed files that have nothing to do with the dots and are in no commit. They stay as they are.
    pub others: usize,
}

impl Traffic {
    /// What is known without asking the server. The problem says why nothing can be sent or fetched.
    pub fn read(repo: &Repo) -> (Self, Option<Problem>) {
        let mut traffic = Self::default();
        let problem = traffic.fill(repo).err().map(|error| Problem::of(&error));
        (traffic, problem)
    }

    fn fill(&mut self, repo: &Repo) -> Result<()> {
        no_link(repo)?;
        let branch = repo.branch();
        // The branch comes first, because half of a merge also leaves files that nobody can read.
        let (branch, loose) = match (branch, repo.loose()) {
            (Err(error), Err(_)) => return Err(error),
            (branch, loose) => (branch, loose?),
        };
        self.others = loose.others;
        let here = branch.as_ref().map_or("HEAD", |branch| &branch.here).to_string();
        let there = branch.as_ref().ok().and_then(|branch| branch.there.clone());
        self.there.clone_from(&there);
        let base = there.as_ref().and_then(|there| repo.base(&here, there)).unwrap_or_else(|| here.clone());
        // Without a server, at least the changes since the last commit are known.
        self.unsent = changes::since(repo, &base, Path::new(""), &loose)?;
        let branch = branch?;
        let Some(there) = there else { return Err(trouble::unknown_branch(&branch.name).into()) };
        self.outgoing = repo.outgoing(&there, &here)?;
        if base == there {
            return Ok(());
        }
        let incoming = repo.log(&format!("{here}..{there}"), None, RECENT)?;
        self.waiting = changes::between(repo, &base, &there, &incoming)?;
        self.along = repo.foreign(&base, &there)?;
        if base == here && loose.dots.is_empty() {
            return Ok(());
        }
        // Whether both sides fit is only known after a try.
        let aside = repo.aside(false)?;
        let (small, _) = by_size(repo, &loose);
        let now = if small.is_empty() { here } else { aside.snapshot(&here, &small, &loose.out)? };
        let merged = aside.merge(&now, &there)?;
        let (dots, foreign): (Vec<_>, Vec<_>) =
            merged.conflicts.into_iter().partition(|file| file.starts_with(CONFIG));
        self.conflicts =
            dots.iter().filter_map(|file| Some(file.strip_prefix(CONFIG).ok()?.into())).collect();
        if foreign.is_empty() { Ok(()) } else { Err(does_not_fit(repo, &foreign).into()) }
    }

    /// The commits that have nothing to do with the dots, but would be sent with them.
    pub fn foreign(&self) -> impl Iterator<Item = &Entry> {
        self.outgoing.iter().filter(|entry| entry.is_foreign())
    }
}

/// Files that are in no commit, those that can be sent and those that are too large for that.
fn by_size(repo: &Repo, loose: &Loose) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let size = |file: &PathBuf| repo.folder.join(file).symlink_metadata().map_or(0, |data| data.len());
    // Nothing of a file is sent that is only taken out.
    loose.dots.iter().cloned().partition(|file| loose.out.contains(file) || size(file) <= MOST_BYTES)
}

/// Behind a link, everything would be outside of the repository, and nobody else would get it.
pub fn no_link(repo: &Repo) -> Result<(), Problem> {
    let folder = repo.folder.join(CONFIG);
    if !folder.is_symlink() {
        return Ok(());
    }
    let place = crate::paths::display(&folder);
    let problem = Problem::new(format!("{place} is a link"), "Put a real folder in its place.");
    Err(problem
        .because("Git does not look behind it, so no other computer gets what is in there.")
        .after_change())
}

fn does_not_fit(repo: &Repo, files: &[PathBuf]) -> Problem {
    let names: Vec<String> = files.iter().map(|file| file.display().to_string()).collect();
    let place = crate::paths::display(&repo.folder);
    Problem::new(
        "Files that do not belong to the dots were changed on both sides",
        format!("Bring them together with Git in {place} first."),
    )
    .because("They are in the same repository, so nothing can go on without them.")
    .showing(names.join("\n"))
    .after_change()
}

/// One try to bring both sides together.
struct Try<'a> {
    dots: &'a Dots,
    order: &'a Exchange,
    live: &'a Live,
    cancel: &'a Cancel,
    copies: Copies,
    /// How many changes came and went, and files that stay because of their size.
    got: usize,
    sent: usize,
    /// How many files came that have nothing to do with the dots.
    along: usize,
    too_large: Vec<PathBuf>,
}

pub fn run(dots: &Dots, order: &Exchange, live: &Live, cancel: &Cancel) -> Result<Done> {
    let copies = Copies::new(&dots.copies, "conflict")?;
    let mut sync =
        Try { dots, order, live, cancel, copies, got: 0, sent: 0, along: 0, too_large: Vec::new() };
    for _ in 0..TRIES {
        match sync.once() {
            Ok(Pushed::Sent) => return Ok(sync.done(None)),
            Ok(Pushed::TooLate) => {}
            // The files here are new already, and that has to be said.
            Err(error) if error.is::<Cancelled>() && sync.got + sync.along > 0 => {
                return Ok(sync.done(Some("Stopped before everything was sent")));
            }
            Err(error) => return Err(error),
        }
    }
    Err(Problem::new("The other computers are faster", "Try again in a moment.")
        .because("Whenever this one wanted to send, there was something new again.")
        .into())
}

impl Try<'_> {
    fn gets(&self) -> bool {
        self.order.direction != Direction::Send
    }

    fn sends(&self) -> bool {
        self.order.direction != Direction::Get
    }

    fn once(&mut self) -> Result<Pushed> {
        let (repo, live) = (&self.dots.repo, self.live);
        live.step(ASK, "Asking the server");
        repo.fetch(&repo.branch()?.name, live, self.cancel)?;
        let Branch { name, mut here, there } = repo.branch()?;
        let Some(there) = there else { return Err(trouble::unknown_branch(&name).into()) };
        let loose = repo.loose()?;
        if self.sends() {
            self.ask_for_foreign(&repo.outgoing(&there, &here)?)?;
        }

        live.step(JOIN, "Bringing both sides together");
        let mut base = repo.base(&here, &there).unwrap_or_default();
        let has_news = base != there;
        let incoming = repo.log(&format!("{here}..{there}"), None, RECENT)?;
        let news = if has_news { changes::between(repo, &base, &there, &incoming)? } else { Vec::new() };
        let along = if has_news && self.gets() { repo.foreign(&base, &there)? } else { Vec::new() };
        // If the new commits have nothing to do with the changes here, they come first, and no merge is needed.
        let is_apart = !news.iter().any(|new| loose.dots.iter().any(|file| touch(file, &new.path)));
        if self.gets() && has_news && base == here && is_apart {
            repo.advance(&there, live)?;
            (here, base) = (there.clone(), there.clone());
        }
        let is_split = base != there;
        if self.sends() || is_split {
            let (small, large) = by_size(repo, &loose);
            self.too_large = large;
            if !small.is_empty() {
                for file in loose.staged.iter().filter(|file| small.contains(file)) {
                    if let Some(bytes) = repo.staged(file)? {
                        self.copies.write(&Path::new("staged").join(file.strip_prefix(CONFIG)?), &bytes)?;
                    }
                }
                repo.commit(&small, &loose.out, &self.message()?, live)?;
                here = repo.branch()?.here;
                if self.sends() {
                    // Somebody can have made a commit since the question above. From here on, `here` stays the same.
                    self.ask_for_foreign(&repo.outgoing(&there, &here)?)?;
                }
            }
        }
        let tip = match (is_split, base == here) {
            (true, true) => there.clone(),
            (true, false) => self.join(repo.merge(&here, &there)?, &here, &there)?,
            (false, _) => here.clone(),
        };
        if self.gets() {
            if tip != here {
                repo.advance(&tip, live)?;
            }
            // Where the version of this computer has won, nothing came.
            let came: Vec<&Change> = news.iter().filter(|new| !self.keeps_own(&new.path)).collect();
            self.got += came.len();
            for new in came {
                let from = new.by.as_ref().and_then(|commit| commit.computer()).unwrap_or_default();
                live.line(new.path.display().to_string(), from);
            }
            self.along += along.len();
            along.iter().for_each(|file| live.line(file.display().to_string(), "not of the dots"));
        }
        if !self.sends() || tip == there {
            return Ok(Pushed::Sent);
        }

        self.cancel.check()?;
        let going = changes::between(repo, &there, &tip, &[])?;
        live.step(SEND, "Sending");
        going.iter().for_each(|change| live.line(change.path.display().to_string(), ""));
        let pushed = repo.push(&tip, &name, live, self.cancel)?;
        self.sent = going.len();
        Ok(pushed)
    }

    /// Whether somebody wants the version of this computer for a file, and for what the other one has in its place.
    fn keeps_own(&self, path: &Path) -> bool {
        let is_mine = |(file, winner): &(OsString, Winner)| *winner == Winner::Mine && path.starts_with(file);
        self.order.winners.iter().any(is_mine)
    }

    /// Nothing is sent that somebody has not agreed to.
    fn ask_for_foreign(&self, outgoing: &[Entry]) -> Result<()> {
        let is_new = |entry: &&Entry| entry.is_foreign() && !self.order.agreed.contains(&entry.commit.id);
        let titles: Vec<&str> = outgoing.iter().filter(is_new).map(|entry| &*entry.commit.title).collect();
        let title = match titles.len() {
            0 => return Ok(()),
            1 => "A commit has files that do not belong to the dots".to_string(),
            number => format!("{number} commits have files that do not belong to the dots"),
        };
        let problem = Problem::new(title, "Say on the page Dots that they may go along.")
            .because("They are in the same repository, so they go along or everything waits.");
        Err(Need::Answer.with(problem.showing(titles.join("\n")).after_change()))
    }

    /// Makes one commit out of two. Where both have changed the same file, the order says who wins.
    fn join(&self, merged: Merged, here: &str, there: &str) -> Result<String> {
        let repo = &self.dots.repo;
        let foreign: Vec<PathBuf> =
            merged.conflicts.iter().filter(|file| !file.starts_with(CONFIG)).cloned().collect();
        if !foreign.is_empty() {
            return Err(does_not_fit(repo, &foreign).into());
        }
        let mut winners = Vec::new();
        let mut open = Vec::new();
        for file in &merged.conflicts {
            let name = file.strip_prefix(CONFIG)?;
            let winner = self.order.winners.iter().find(|(known, _)| name == Path::new(known));
            match winner.filter(|_| self.has_seen(name, there)) {
                Some((_, Winner::Mine)) => winners.push((file.clone(), here.to_string())),
                Some((_, Winner::Theirs)) => winners.push((file.clone(), there.to_string())),
                None => open.push(name.display().to_string()),
            }
        }
        if !open.is_empty() {
            let title = match open.len() {
                1 => format!("“{}” was changed on both sides", open[0]),
                number => format!("{number} files were changed on both sides"),
            };
            let problem = Problem::new(title, "Choose on the page Dots which version stays.").because(
                "This computer and another one have changed the same place. Both versions are still there.",
            );
            return Err(Need::Answer.with(problem.showing(open.join("\n")).after_change()));
        }
        let mut tree = merged.tree.clone();
        if !winners.is_empty() {
            for (file, _) in &winners {
                for (side, commit) in [("here", here), ("there", there)] {
                    self.keep(file, side, commit)?;
                }
            }
            tree = repo.aside(true)?.settle(&merged, &winners, [here, there])?;
        }
        let message = self.message()?;
        let mut arguments = vec!["commit-tree", "-p", here, "-p", there, "-m", &message];
        let signs = repo.line(&["config", "--type=bool", "commit.gpgSign"]);
        arguments.extend(signs.is_ok_and(|signs| signs == "true").then_some("-S"));
        arguments.push(&tree);
        repo.act(self.live, &arguments, b"")
    }

    /// Whether a file on the server is still the one that somebody has chosen for or against.
    fn has_seen(&self, name: &Path, there: &str) -> bool {
        let Some(seen) = &self.order.seen else { return false };
        let versions = self.dots.repo.identities(&[seen.clone(), there.into()], name);
        seen == there || versions.is_ok_and(|versions| versions.len() == 2 && versions[0] == versions[1])
    }

    /// Keeps the version of one side.
    fn keep(&self, file: &Path, side: &str, commit: &str) -> Result<()> {
        for (about, name) in parts(&self.dots.repo.tree(commit, file)?).filter_map(halves) {
            // Another repository inside of this one has no content here.
            let Some((_, id)) = about.split_once(" blob ") else { continue };
            let name = path(name);
            let place = Path::new(side).join(name.strip_prefix(CONFIG)?);
            self.copies.write(&place, &self.dots.repo.blob(id)?)?;
        }
        Ok(())
    }

    /// The same words that `dots` uses, so that everybody can tell where a change comes from.
    fn message(&self) -> Result<String> {
        Ok(format!("dots: {} {}", self.dots.computer, now()?))
    }

    fn done(self, instead: Option<&str>) -> Done {
        let count = |number: usize| if number == 1 { "1 change".into() } else { format!("{number} changes") };
        let mut text = match (self.got, self.sent) {
            _ if instead.is_some() => instead.unwrap_or_default().into(),
            (0, 0) if self.along > 0 => format!("Got {}", others(self.along)),
            (0, 0) if self.order.direction == Direction::Get => "There is nothing new".into(),
            (0, 0) if self.order.direction == Direction::Send => "There is nothing to send".into(),
            (0, 0) => "Everything is the same already".into(),
            (0, sent) => format!("Sent {}", count(sent)),
            (got, 0) => format!("Got {}", count(got)),
            (got, sent) => format!("Got {} and sent {sent}", count(got)),
        };
        if self.along > 0 && self.got + self.sent > 0 {
            text += &format!(", and {}", others(self.along));
        }
        let mut large = self.too_large.iter().filter_map(|file| file.file_name());
        if let Some(name) = large.next() {
            let rest = large.count();
            let others = if rest > 0 { format!(" and {rest} more") } else { String::new() };
            text += &format!(". “{}”{others} stays here, because of its size", name.display());
        }
        self.live.result(text.clone());
        Done { text, is_bad: instead.is_some() || !self.too_large.is_empty(), copies: self.copies.folder() }
    }
}

/// The files that come along because the dots are in the same repository.
pub fn others(count: usize) -> String {
    if count == 1 {
        "1 other file of the configuration".into()
    } else {
        format!("{count} other files of the configuration")
    }
}

/// Whether a file that is in no commit and a change are about the same place.
fn touch(loose: &Path, change: &Path) -> bool {
    loose.strip_prefix(CONFIG).is_ok_and(|loose| loose.starts_with(change) || change.starts_with(loose))
}
