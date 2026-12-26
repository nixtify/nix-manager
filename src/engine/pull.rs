//! Changes to the configuration that wait on the server, and how to get them without losing anything.

use std::fs;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use super::{
    changed::Changed,
    dots::{self, Repo},
    explain::Problem,
    live::Live,
    nixlog::{self, Reader},
    place::Place,
    prepare,
    run::{self, Said, git},
};
use crate::util::Cancel;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Commit {
    pub id: String,
    pub title: String,
    pub author: String,
    pub time: i64,
}

/// More of them fit into no window.
const RECENT: usize = 20;

/// How the folder compares to the server.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Remote {
    pub branch: String,
    /// Commits that are only here.
    pub ahead: usize,
    /// Commits that are only on the server, newest first.
    pub waiting: Vec<Commit>,
    /// Files that were changed here and are in no commit.
    pub changed: usize,
    /// The last commits that are here, newest first.
    pub recent: Vec<Commit>,
}

impl Remote {
    /// What is known without asking the server.
    pub fn read(place: &Place) -> Option<Self> {
        let ask = |arguments: &[&str]| run::read(git(&place.folder, arguments)).ok();
        let branch = ask(&["branch", "--show-current"])?.trim().to_string();
        let upstream = format!("origin/{branch}");
        let changed = ask(&["status", "--porcelain"])?.lines().count();
        let format = "--format=%h%x1f%s%x1f%an%x1f%ct";
        let log = ask(&["log", &format!("--max-count={RECENT}"), format]).unwrap_or_default();
        let recent = log.lines().filter_map(Commit::read).collect();
        if branch.is_empty() || ask(&["rev-parse", "--verify", "--quiet", &upstream]).is_none() {
            return Some(Self { branch, changed, recent, ..Self::default() });
        }
        let ahead = ask(&["rev-list", "--count", &format!("{upstream}..HEAD")])?.trim().parse().unwrap_or(0);
        let log = ask(&["log", "--max-count=100", format, &format!("HEAD..{upstream}")])?;
        Some(Self { branch, ahead, waiting: log.lines().filter_map(Commit::read).collect(), changed, recent })
    }

    pub fn is_split(&self) -> bool {
        self.ahead > 0 && !self.waiting.is_empty()
    }
}

impl Commit {
    /// Reads a line in the format `%h%x1f%s%x1f%an%x1f%ct`.
    pub fn read(line: &str) -> Option<Self> {
        let mut parts = line.split('\x1f').map(str::to_string);
        let (id, title, author) = (parts.next()?, parts.next()?, parts.next()?);
        Some(Self { id, title, author, time: parts.next()?.parse().ok()? })
    }
}

/// Asks the server. This only updates what Git knows about it, not the files.
pub fn fetch(place: &Place) -> Result<()> {
    if !place.is_git() || run::read(git(&place.folder, &["remote"]))?.lines().all(|name| name != "origin") {
        return Ok(());
    }
    let branch = run::read(git(&place.folder, &["branch", "--show-current"]))?;
    let command = git(&place.folder, &["fetch", "--quiet", "--no-tags", "origin", branch.trim()]);
    run::read_within(command, std::time::Duration::from_secs(20)).map(drop)
}

/// What new commits have brought.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Arrived {
    pub commits: usize,
    /// Whether the next build uses other versions of the sources.
    pub has_lock: bool,
}

/// Brings the new commits into the folder. The own changes stay, also those of the lock file. If there are none in it, the
/// one of the commits comes with them, because it belongs to their files.
pub fn pull(place: &Place, live: &Live) -> Result<Arrived> {
    let folder = &place.folder;
    place.check_conflicts()?;
    let Some(remote) = Remote::read(place) else { bail!("This is not a Git folder") };
    if remote.is_split() {
        return Err(Problem::new(
            "Both sides have new commits",
            format!("Bring them together in {} first.", crate::paths::display(folder)),
        )
        .because("Some are only here and some only on the server.")
        .after_change()
        .into());
    }
    if remote.waiting.is_empty() {
        return Ok(Arrived::default());
    }
    let upstream = format!("origin/{}", remote.branch);
    Repo::at(folder.clone()).has_room_for(&upstream)?;
    // The lock file is not a text to merge. The local one is kept, and Nix adds what the new version needs.
    let lock = place.lock();
    let is_changed =
        !run::read(git(folder, &["status", "--porcelain", "--", "flake.lock"]))?.trim().is_empty();
    let local = if is_changed { Some(fs::read(&lock)?) } else { None };
    let is_other = ["diff", "--name-only", "HEAD", &upstream, "--", "flake.lock"];
    let has_lock = !is_changed && !run::read(git(folder, &is_other))?.trim().is_empty();
    if let Some(text) = &local {
        prepare::keep_lock(text)?;
        run::read(git(folder, &["restore", "--source=HEAD", "--staged", "--worktree", "--", "flake.lock"]))?;
    }
    // Without being told, Git replaces files that it ignores.
    let merge = ["merge", "--ff-only", "--autostash", "--no-overwrite-ignore", &upstream];
    let looks = || run::read(git(folder, &["status", "--porcelain"])).ok();
    let before = looks();
    let merged = run::read(git(folder, &merge));
    // Git can also stop when some of the files are new already.
    if merged.is_ok() || before.is_none() || looks() != before {
        live.has_changed(Changed::Configuration);
    }
    if let Some(text) = &local {
        crate::util::write_atomic(&lock, text, 0o644)?;
    }
    place.check_conflicts()?;
    merged.map_err(|error| match error.downcast_ref::<Said>() {
        Some(said) => dots::explain(&said.all).into(),
        None => error,
    })?;
    if local.is_some() {
        // The files are new already, so stopping here would leave them without what belongs to them.
        let cancel = Cancel::default();
        nixlog::follow(place.nix(&["flake", "lock"]), &cancel, &mut Reader::new(live).without_tiles())?;
    }
    Ok(Arrived { commits: remote.waiting.len(), has_lock })
}

#[cfg(test)]
mod tests {
    use std::{path::Path, process::Command};

    use super::*;

    fn git_in(folder: &Path, arguments: &[&str]) {
        let mut command = Command::new("git");
        command.args([
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.org",
            "-c",
            "init.defaultBranch=main",
        ]);
        command.args(["-c", "commit.gpgsign=false"]).arg("-C").arg(folder).args(arguments);
        run::read(command).unwrap();
    }

    #[test]
    fn new_commits_arrive_and_local_changes_stay() {
        let start = std::env::temp_dir().join(format!("nix-manager-pull-{}", std::process::id()));
        let (server, here) = (start.join("server"), start.join("here"));
        fs::create_dir_all(&server).unwrap();
        git_in(&server, &["init", "-q"]);
        for name in ["one", "two"] {
            fs::write(server.join(name), "old\n").unwrap();
        }
        git_in(&server, &["add", "."]);
        git_in(&server, &["commit", "-qm", "Start"]);
        git_in(&start, &["clone", "-q", "server", "here"]);
        fs::write(server.join("one"), "new\n").unwrap();
        git_in(&server, &["commit", "-qam", "Change one"]);
        fs::write(here.join("two"), "mine\n").unwrap();

        let place = Place { folder: here.clone(), host: "x".into() };
        let remote = Remote::read(&place).unwrap();
        assert!(remote.waiting.is_empty());
        assert_eq!(remote.recent.iter().map(|commit| &commit.title[..]).collect::<Vec<_>>(), ["Start"]);
        fetch(&place).unwrap();
        let remote = Remote::read(&place).unwrap();
        assert_eq!((remote.waiting.len(), remote.waiting[0].title.as_str()), (1, "Change one"));
        assert_eq!((remote.changed, remote.ahead), (1, 0));
        let before = place.fingerprint();
        let arrived = pull(&place, &Live::default()).unwrap();
        assert_eq!(arrived, Arrived { commits: 1, has_lock: false });
        assert_eq!(fs::read_to_string(here.join("one")).unwrap(), "new\n");
        assert_eq!(fs::read_to_string(here.join("two")).unwrap(), "mine\n");
        assert_ne!(before, place.fingerprint());

        // A lock file belongs to its commit.
        fs::write(server.join("flake.lock"), "theirs\n").unwrap();
        git_in(&server, &["add", "."]);
        git_in(&server, &["commit", "-qm", "Update"]);
        fetch(&place).unwrap();
        let arrived = pull(&place, &Live::default()).unwrap();
        assert_eq!(arrived, Arrived { commits: 1, has_lock: true });
        assert_eq!(fs::read_to_string(here.join("flake.lock")).unwrap(), "theirs\n");

        // One that is only here, and that Git ignores, has the name of something new.
        fs::write(here.join(".git/info/exclude"), "local\n").unwrap();
        fs::write(here.join("local"), "mine\n").unwrap();
        fs::write(server.join("local"), "theirs\n").unwrap();
        git_in(&server, &["add", "."]);
        git_in(&server, &["commit", "-qm", "Add another"]);
        fetch(&place).unwrap();
        let live = Live::default();
        let problem = Problem::of(&pull(&place, &live).unwrap_err());
        assert_eq!(problem.title, "Files that Git does not know are in the way");
        assert!(problem.excerpt.contains("local"), "{}", problem.excerpt);
        assert_eq!(fs::read_to_string(here.join("local")).unwrap(), "mine\n");
        assert_eq!(fs::read_to_string(here.join("two")).unwrap(), "mine\n");
        assert_eq!(live.lock().changed, Changed::Nothing);
        fs::remove_dir_all(start).unwrap();
    }
}
