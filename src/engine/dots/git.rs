//! What Git knows about the repository. The name of a file can be anything, so every list comes with zeros between its
//! parts, and paths are never read as text or as a pattern.

use std::{
    collections::{BTreeSet, HashSet},
    ffi::{OsStr, OsString},
    fs,
    ops::Deref,
    os::unix::{ffi::OsStrExt, fs::DirBuilderExt},
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use anyhow::Result;

use super::{CONFIG, trouble};
use crate::{
    engine::{
        changed::Changed,
        explain::Problem,
        live::Live,
        pull::Commit,
        run::{self, git},
    },
    util::Cancel,
};

/// Text files are never larger. Git does not look into other ones.
pub const LARGE: u64 = 1 << 20;
/// Writes files into the list of Git as they are now. The other one takes them out of it, also if they are still here.
pub const STAGE: [&str; 6] = ["update-index", "--add", "--remove", "--replace", "-z", "--stdin"];
const LET_GO: [&str; 4] = ["update-index", "--force-remove", "-z", "--stdin"];
const FETCH: [&str; 4] = ["fetch", "--quiet", "--no-tags", "origin"];
/// The settings of somebody can say that tags and repositories inside of this one go along, but nobody is asked then.
const PUSH: [&str; 5] = ["push", "--quiet", "--no-follow-tags", "--recurse-submodules=no", "origin"];
/// How a server says that it has something newer. Older ones only say that a branch is at one commit "but expected" another.
const TOO_LATE: [&str; 4] =
    ["(fetch first)", "(non-fast-forward)", "(incorrect old value provided)", "but expected"];
/// The first letter of every commit in a list. It is in no title that a person has written.
const COMMIT: u8 = 0x1e;
/// What Git leaves in its folder while something is half done.
const HALF_DONE: [&str; 5] =
    ["rebase-merge", "rebase-apply", "MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD"];

#[derive(Clone, Debug, PartialEq)]
pub struct Repo {
    pub folder: PathBuf,
    /// Where an `Aside` has its folder.
    pub(super) side: PathBuf,
    /// Other places for the list of files and for new objects, see `Aside`.
    index: Option<PathBuf>,
    objects: Option<PathBuf>,
}

/// The same repository with a list of files of its own, so that nothing is seen of the work. The list is gone after it.
pub struct Aside {
    repo: Repo,
    folder: PathBuf,
}

/// The branch that is checked out.
#[derive(Clone, Debug, PartialEq)]
pub struct Branch {
    pub name: String,
    /// The last commit here.
    pub here: String,
    /// The last commit on the server, as far as that is known here.
    pub there: Option<String>,
}

/// Files that are in no commit as they are now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loose {
    /// Those of the dots, seen from the repository.
    pub dots: BTreeSet<PathBuf>,
    /// Those among them that Git has never heard of.
    pub new: Vec<PathBuf>,
    /// Those among them that Git was told to forget. If they are still here, it ignores them, and nobody else gets them.
    pub out: BTreeSet<PathBuf>,
    /// Those among them with an earlier version that was staged. It is in no commit, and nowhere else.
    pub staged: Vec<PathBuf>,
    /// How many others there are. Nothing in here ever touches them.
    pub others: usize,
}

/// A commit and the files in it. A merge has none, because they are in the commits that it brings together. Only
/// `Repo::outgoing` names what somebody has changed in the merge itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub commit: Commit,
    pub files: Vec<PathBuf>,
}

impl Entry {
    /// Whether something in it has nothing to do with the dots.
    pub fn is_foreign(&self) -> bool {
        self.foreign_files().next().is_some()
    }

    pub fn foreign_files(&self) -> impl Iterator<Item = &PathBuf> {
        self.files.iter().filter(|file| !file.starts_with(CONFIG))
    }
}

/// Two versions of everything, brought together.
#[derive(Clone, Debug, PartialEq)]
pub struct Merged {
    pub tree: String,
    /// Files that were changed in two ways.
    pub conflicts: Vec<PathBuf>,
}

pub enum Pushed {
    Sent,
    /// Somebody else has sent something in the meantime.
    TooLate,
}

impl Repo {
    pub fn at(folder: PathBuf) -> Self {
        Self { folder, side: crate::paths::cache_dir(), index: None, objects: None }
    }

    /// A command that does the same whatever the settings of Git say. It never asks for a password: whoever has to sign
    /// in gets help for that.
    pub fn command(&self, arguments: &[&str]) -> Command {
        let large = format!("core.bigFileThreshold={LARGE}");
        let settings = [
            ["-c", &large],
            ["-c", "color.ui=false"],
            ["-c", "diff.suppressBlankEmpty=false"],
            ["-c", "log.showSignature=false"],
            // Both sides of a conflict have the same name then.
            ["-c", "merge.renames=false"],
        ];
        let mut command = git(&self.folder, &["--literal-pathspecs"]);
        command.args(settings.as_flattened()).args(arguments).env("GIT_ASKPASS", "");
        command.envs(self.index.iter().map(|place| ("GIT_INDEX_FILE", place)));
        command.envs(self.objects.iter().map(|place| ("GIT_OBJECT_DIRECTORY", place)));
        command
    }

    fn output(&self, arguments: &[&str], input: &[u8]) -> Result<Output> {
        run::output(self.command(arguments), input)
    }

    /// The answer to a question. If there is none, the error says why.
    pub fn read(&self, arguments: &[&str], input: &[u8]) -> Result<Vec<u8>> {
        answer(self.output(arguments, input)?)
    }

    /// The answer about one file or folder of the dots, or about all of them, but not about some.
    pub fn read_below(&self, arguments: &[&str], below: &Path, but: &[PathBuf]) -> Result<Vec<u8>> {
        let mut command = self.command(&[&["--no-literal-pathspecs"], arguments].concat());
        let place = |how: &str, path: &Path| {
            let mut place = OsString::from(how);
            place.push(Path::new(CONFIG).join(path));
            place
        };
        command.arg("--").arg(place(":(literal)", below));
        command.args(but.iter().map(|path| place(":(exclude,literal)", path)));
        answer(run::output(command, b"")?)
    }

    /// An answer of one line.
    pub fn line(&self, arguments: &[&str]) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.read(arguments, b"")?).trim_end_matches('\n').into())
    }

    /// Changes something here, and writes down what was done.
    pub fn act(&self, live: &Live, arguments: &[&str], input: &[u8]) -> Result<String> {
        live.log.command(&self.command(arguments));
        let output = self.output(arguments, input)?;
        String::from_utf8_lossy(&output.stderr).lines().for_each(|line| live.log.line(line));
        Ok(String::from_utf8_lossy(&answer(output)?).trim_end().into())
    }

    /// Talks to the server. The error is everything that was said.
    fn talk(&self, live: &Live, cancel: &Cancel, arguments: &[&str]) -> Result<Result<(), String>> {
        let mut said = String::new();
        // A connection over which nothing comes any more is given up.
        let patience = ["-c", "http.lowSpeedLimit=1", "-c", "http.lowSpeedTime=30"];
        let command = self.command(&[&patience, arguments].concat());
        let outcome = run::follow(command, &live.log, cancel, |line| said += &format!("{line}\n"))?;
        Ok(if outcome.is_ok() { Ok(()) } else { Err(said) })
    }

    /// Where Git keeps something of its own.
    pub fn place(&self, name: &str) -> Result<PathBuf> {
        let place = self.read(&["rev-parse", "--git-path", name], b"")?;
        Ok(self.folder.join(path(place.strip_suffix(b"\n").unwrap_or(&place))))
    }

    /// The branch, if everything is in a state in which something can be sent or fetched.
    pub fn branch(&self) -> Result<Branch> {
        let shown = crate::paths::display(&self.folder);
        let own = self.place("").map_err(|_| {
            Problem::new(
                format!("{shown} is not a Git repository"),
                "Look at the settings of dots in your configuration.",
            )
            .because("They say that the dots are in there.")
            .after_change()
        })?;
        if HALF_DONE.iter().any(|name| own.join(name).exists()) {
            return Err(Problem::new(
                "Something in the repository is only half done",
                "End it there with Git, then try again.",
            )
            .because(format!("A merge or a rebase was begun in {shown}."))
            .after_change()
            .into());
        }
        let id =
            |name: &str| self.line(&["rev-parse", "--verify", "--quiet", &format!("{name}^{{commit}}")]).ok();
        let Some(here) = id("HEAD") else {
            return Err(Problem::new(
                "The repository is still empty",
                format!("Make a first commit in {shown}."),
            )
            .because("There is no commit in it that anybody could get.")
            .after_change()
            .into());
        };
        let Ok(name) = self.line(&["symbolic-ref", "--quiet", "--short", "HEAD"]) else {
            return Err(Problem::new(
                "No branch is checked out",
                format!("Switch back to your branch in {shown}, then try again."),
            )
            .because("The repository shows an old commit.")
            .after_change()
            .into());
        };
        if self.line(&["config", "remote.origin.url"]).is_err() {
            return Err(Problem::new(
                "The repository has no server",
                format!("Add it in {shown} under the name “origin”."),
            )
            .because("Without one there is nobody to share with.")
            .after_change()
            .into());
        }
        let there = id(&format!("refs/remotes/origin/{name}"));
        Ok(Branch { name, here, there })
    }

    pub fn loose(&self) -> Result<Loose> {
        let list = |files: &str, below: &[&str]| {
            // A repository inside of this one is only a number for Git, and none of its files would be sent.
            let start = ["status", "--porcelain=v1", "-z", "--no-renames", "--ignore-submodules=all", files];
            self.read(&[&start, below].concat(), b"")
        };
        let all = list("--untracked-files=normal", &[])?;
        let mut others = 0;
        for (state, file) in parts(&all).filter_map(|line| line.split_at_checked(3)) {
            if [b"DD", b"AU", b"UD", b"UA", b"DU", b"AA", b"UU"].iter().any(|both| state.starts_with(*both)) {
                return Err(Problem::new(
                    format!("{} has a conflict that has to be solved first", path(file).display()),
                    format!("Correct it in {}, then try again.", crate::paths::display(&self.folder)),
                )
                .because("Git has left both versions in the file.")
                .after_change()
                .into());
            }
            others += usize::from(!path(file).starts_with(CONFIG));
        }
        let mut loose = Loose { others, ..Loose::default() };
        let dots = list("--untracked-files=all", &["--", CONFIG])?;
        for (state, file) in parts(&dots).filter_map(|line| line.split_at_checked(3)) {
            // One that Git does not know yet.
            if !file.ends_with(b"/") {
                loose.new.extend(state.starts_with(b"??").then(|| path(file)));
                loose.out.extend(state.starts_with(b"D").then(|| path(file)));
                let is_staged = b"MTARC".contains(&state[0]) && state[1] != b' ';
                loose.staged.extend(is_staged.then(|| path(file)));
                loose.dots.insert(path(file));
            }
        }
        // One that is not ignored is new again, so it stays with the others.
        let Loose { new, out, .. } = &mut loose;
        out.retain(|file| !new.contains(file));
        Ok(loose)
    }

    /// The folders of the dots in which there is something that Git does not ignore.
    pub fn known_folders(&self) -> Result<HashSet<OsString>> {
        let ask = ["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", CONFIG];
        let text = self.read(&ask, b"")?;
        Ok(parts(&text).filter_map(|file| path(file).iter().nth(1).map(OsStr::to_os_string)).collect())
    }

    /// What Git leaves out below a folder of the dots, seen from there. A folder stands for everything in it.
    pub fn ignored(&self, below: &Path) -> Result<HashSet<PathBuf>> {
        let ask = ["ls-files", "-z", "--others", "--ignored", "--exclude-standard", "--directory"];
        let text = self.read_below(&ask, below, &[])?;
        let place = Path::new(CONFIG).join(below);
        Ok(parts(&text).filter_map(|file| Some(path(file).strip_prefix(&place).ok()?.into())).collect())
    }

    /// Files outside of the dots that are different in two commits.
    pub fn foreign(&self, one: &str, other: &str) -> Result<Vec<PathBuf>> {
        let text = self.read(&["diff", "--name-only", "-z", "--no-renames", one, other, "--"], b"")?;
        Ok(parts(&text).map(path).filter(|file| !file.starts_with(CONFIG)).collect())
    }

    pub fn base(&self, one: &str, other: &str) -> Option<String> {
        self.line(&["merge-base", one, other]).ok()
    }

    /// The newest commits first. `what` is a range or a commit, and `below` a file or a folder of the dots.
    pub fn log(&self, what: &str, below: Option<&Path>, most: usize) -> Result<Vec<Entry>> {
        self.list(&[&format!("--max-count={most}"), what], below)
    }

    /// Every commit that goes along if the one here is sent, the newest first. Somebody can also have changed something
    /// in a merge itself, and that is in no other commit.
    pub fn outgoing(&self, there: &str, here: &str) -> Result<Vec<Entry>> {
        let range = format!("{there}..{here}");
        // This does the merge once more and names what is not the same. With more than two sides Git cannot do that, so
        // there it is everything that is on none of them.
        let mut entries = self.list(&["--max-parents=2", "--remerge-diff", &range], None)?;
        entries.extend(self.list(&["--min-parents=3", "--cc", &range], None)?);
        Ok(entries)
    }

    fn list(&self, what: &[&str], below: Option<&Path>) -> Result<Vec<Entry>> {
        // Otherwise Git leaves out the side of a merge that has lost.
        let start = ["log", "-z", "--name-only", "--full-history", "--no-renames"];
        let arguments = [&start[..], &["--format=%x1e%h%x1f%s%x1f%an%x1f%ct"], what].concat();
        let text = match below {
            Some(below) => self.read_below(&arguments, below, &[])?,
            None => self.read(&[&arguments[..], &["--"]].concat(), b"")?,
        };
        let mut entries: Vec<Entry> = Vec::new();
        for part in parts(&text) {
            let line = part.strip_prefix(&[COMMIT]).map(String::from_utf8_lossy);
            if let Some(commit) = line.and_then(|line| Commit::read(&line)) {
                entries.push(Entry { commit, files: Vec::new() });
            } else if let Some(entry) = entries.last_mut() {
                // The first name stands on a line of its own.
                let name = part.strip_prefix(b"\n").filter(|_| entry.files.is_empty()).unwrap_or(part);
                entry.files.push(path(name));
            }
        }
        Ok(entries)
    }

    /// Asks the server for the branch. That changes no file.
    pub fn fetch(&self, branch: &str, live: &Live, cancel: &Cancel) -> Result<()> {
        let _alone = alone();
        self.talk(live, cancel, &[&FETCH[..], &[&tracked(branch)]].concat())?
            .map_err(|said| trouble::with_server(self, branch, &said))
    }

    /// Does the same for somebody who only looks, without a trace and not for long.
    pub fn fetch_within(&self, branch: &str, limit: Duration) -> Result<()> {
        let _alone = alone();
        let command = self.command(&[&FETCH[..], &[&tracked(branch)]].concat());
        let output = run::output_within(command, limit).map_err(|error| trouble::in_silence(self, error))?;
        if output.status.success() {
            return Ok(());
        }
        Err(trouble::with_server(self, branch, &String::from_utf8_lossy(&output.stderr)))
    }

    /// Sends one commit and all before it.
    pub fn push(&self, commit: &str, branch: &str, live: &Live, cancel: &Cancel) -> Result<Pushed> {
        let from_to = format!("{commit}:refs/heads/{branch}");
        match self.talk(live, cancel, &[&PUSH[..], &[&from_to]].concat())? {
            Ok(()) => Ok(Pushed::Sent),
            Err(said) if TOO_LATE.iter().any(|why| said.contains(why)) => Ok(Pushed::TooLate),
            Err(said) => Err(trouble::with_server(self, branch, &said)),
        }
    }

    /// Writes files into a commit as they are now, and lets those go that are `out`. Everything else stays as it is, also
    /// what is staged. If nothing is different from the last commit, there is no new one.
    pub fn commit(
        &self,
        files: &[PathBuf],
        out: &BTreeSet<PathBuf>,
        message: &str,
        live: &Live,
    ) -> Result<()> {
        // `git commit --only` would be the same, but it stops where a folder has the name of a file that is gone.
        let aside = self.aside(true)?;
        aside.read(&["read-tree", "HEAD"], b"")?;
        aside.stage(files, out)?;
        // Something can be staged and changed back, or a try before this one has stopped after its commit.
        if aside.line(&["write-tree"])? != self.line(&["rev-parse", "HEAD^{tree}"])? {
            aside.act(live, &["commit", "--quiet", "-m", message], b"")?;
            live.has_changed(Changed::Dots);
        }
        self.stage(files, out)
    }

    fn stage(&self, files: &[PathBuf], out: &BTreeSet<PathBuf>) -> Result<()> {
        let (gone, here): (Vec<PathBuf>, Vec<PathBuf>) =
            files.iter().cloned().partition(|file| out.contains(file));
        self.read(&STAGE, &joined(&here))?;
        self.read(&LET_GO, &joined(&gone)).map(drop)
    }

    /// The same repository, but Git knows about new files, so that it compares them as well.
    pub fn aware_of(&self, new: &[PathBuf]) -> Result<Aside> {
        let aside = self.aside(false)?;
        fs::copy(self.place("index")?, aside.folder.join("index"))?;
        aside.read(
            &["add", "--intent-to-add", "--pathspec-from-file=-", "--pathspec-file-nul"],
            &joined(new),
        )?;
        Ok(aside)
    }

    /// Brings two commits together without looking at any file here.
    pub fn merge(&self, here: &str, there: &str) -> Result<Merged> {
        let output = self.output(&["merge-tree", "--write-tree", "-z", "--no-messages", here, there], b"")?;
        // One means that there are conflicts.
        let text = if output.status.code() == Some(1) { output.stdout } else { answer(output)? };
        let mut parts = parts(&text);
        let tree = String::from_utf8_lossy(parts.next().unwrap_or_default()).into();
        let mut conflicts: Vec<PathBuf> = Vec::new();
        let ends = [here, there].map(|side| format!("~{side}"));
        for (_, name) in parts.filter_map(halves) {
            // See `beside`.
            let name = ends.iter().find_map(|end| name.strip_suffix(end.as_bytes())).unwrap_or(name);
            if !conflicts.iter().any(|known| known.as_os_str().as_bytes() == name) {
                conflicts.push(path(name));
            }
        }
        Ok(Merged { tree, conflicts })
    }

    /// Works on the side. Without `keeps`, the new objects are gone after it as well.
    pub fn aside(&self, keeps: bool) -> Result<Aside> {
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let folder = self.side.join(format!("git-{}-{number}", std::process::id()));
        // After a crash, a new program can get the number of the old one.
        let _ = fs::remove_dir_all(&folder);
        fs::DirBuilder::new().recursive(true).mode(0o700).create(folder.join("objects/info"))?;
        let mut aside = Aside { repo: self.clone(), folder };
        aside.repo.index = Some(aside.folder.join("index"));
        if !keeps {
            let shared = fs::canonicalize(self.place("objects")?)?;
            let objects = aside.folder.join("objects");
            fs::write(objects.join("info/alternates"), [shared.as_os_str().as_bytes(), b"\n"].concat())?;
            aside.repo.objects = Some(objects);
        }
        Ok(aside)
    }

    /// All files of a commit that are at this place or below it, one line for each: `mode type id`, a tab and the name.
    pub fn tree(&self, commit: &str, at: &Path) -> Result<Vec<u8>> {
        let mut command = self.command(&["ls-tree", "-r", "-z", commit, "--"]);
        command.arg(at);
        answer(run::output(command, b"")?)
    }

    /// What a file or a folder of the dots is in some commits. Two that are the same have the same answer.
    pub fn identities(&self, commits: &[String], path: &Path) -> Result<Vec<Option<String>>> {
        let below = Path::new(CONFIG).join(path);
        let name = |commit: &String| [commit.as_bytes(), b":", below.as_os_str().as_bytes(), b"\0"].concat();
        let input: Vec<u8> = commits.iter().flat_map(name).collect();
        let text = self.read(&["cat-file", "--batch-check=%(objectname)", "-Z"], &input)?;
        let is_id = |answer: &&str| answer.bytes().all(|byte| byte.is_ascii_hexdigit());
        Ok(parts(&text).map(|part| str::from_utf8(part).ok().filter(is_id).map(str::to_string)).collect())
    }

    /// The bytes of a file as it was staged. A link or another repository has none that are worth to be kept.
    pub fn staged(&self, file: &Path) -> Result<Option<Vec<u8>>> {
        let mut command = self.command(&["ls-files", "--stage", "-z", "--"]);
        command.arg(file);
        let text = answer(run::output(command, b"")?)?;
        // "100644 1f2e… 0", a tab and the name.
        let about = parts(&text).next().and_then(halves).map(|(about, _)| about);
        let id = about
            .as_deref()
            .filter(|about| about.starts_with("100"))
            .and_then(|about| about.split(' ').nth(1));
        id.map(|id| self.blob(id)).transpose()
    }

    /// The bytes of a file as it was once.
    pub fn blob(&self, id: &str) -> Result<Vec<u8>> {
        self.read(&["cat-file", "blob", id], b"")
    }
}

impl Aside {
    /// Lets Git know about some bytes, and says under which name.
    pub fn hash(&self, bytes: &[u8]) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.read(&["hash-object", "-w", "--stdin"], bytes)?).trim().into())
    }

    /// The commit that `commit` would make, on top of another one. Neither the branch nor the files notice.
    pub fn snapshot(&self, on: &str, files: &[PathBuf], out: &BTreeSet<PathBuf>) -> Result<String> {
        self.read(&["read-tree", on], b"")?;
        self.stage(files, out)?;
        let tree = self.line(&["write-tree"])?;
        self.line(&[
            "-c",
            "user.name=dots",
            "-c",
            "user.email=dots",
            "commit-tree",
            "-p",
            on,
            "-m",
            "now",
            &tree,
        ])
    }

    /// What comes out of a merge if one side wins in each file that both have changed. `winners` has the commit of it.
    pub fn settle(&self, merged: &Merged, winners: &[(PathBuf, String)], sides: [&str; 2]) -> Result<String> {
        self.read(&["read-tree", &merged.tree], b"")?;
        let mut list = Vec::new();
        for (file, winner) in winners {
            // Whatever the merge has put there goes, also next to it, and the file or folder of the winner comes.
            let mut names = vec![file.clone()];
            names.extend(sides.map(|side| beside(file, side)));
            for name in names {
                let mut command = self.command(&["ls-files", "-z", "--"]);
                command.arg(name);
                for old in parts(&answer(run::output(command, b"")?)?) {
                    list.extend(
                        [format!("0 {}\t", "0".repeat(winner.len())).as_bytes(), old, b"\0"].concat(),
                    );
                }
            }
            list.extend(self.tree(winner, file)?);
        }
        self.read(&["update-index", "-z", "--index-info"], &list)?;
        self.line(&["write-tree"])
    }
}

impl Deref for Aside {
    type Target = Repo;

    fn deref(&self) -> &Repo {
        &self.repo
    }
}

impl Drop for Aside {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// Git stops if two at once ask for the same branch, so the second one waits.
fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where a branch comes from, and under which name it is known here.
fn tracked(branch: &str) -> String {
    format!("+refs/heads/{branch}:refs/remotes/origin/{branch}")
}

/// The name that Git gives to a file if the other side has a folder there.
fn beside(file: &Path, side: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(format!("~{side}"));
    name.into()
}

impl Commit {
    /// The computer that made it, for a commit of the dots.
    pub fn computer(&self) -> Option<&str> {
        self.title.strip_prefix("dots: ")?.split(' ').next().filter(|name| !name.is_empty())
    }
}

/// The parts of a list with zeros in between.
pub fn parts(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.split(|byte| *byte == 0).filter(|part| !part.is_empty())
}

/// What stands before and after the first tab, which is how Git separates what it says about a file from its name.
pub fn halves(line: &[u8]) -> Option<(String, &[u8])> {
    let at = line.iter().position(|byte| *byte == b'\t')?;
    Some((String::from_utf8_lossy(&line[..at]).into(), &line[at + 1..]))
}

pub fn path(bytes: &[u8]) -> PathBuf {
    OsStr::from_bytes(bytes).into()
}

/// A list of files as Git reads it.
pub fn joined(files: &[PathBuf]) -> Vec<u8> {
    files.iter().flat_map(|file| [file.as_os_str().as_bytes(), b"\0"].concat()).collect()
}

pub fn answer(output: Output) -> Result<Vec<u8>> {
    if output.status.success() {
        return Ok(output.stdout);
    }
    Err(trouble::explain(&String::from_utf8_lossy(&output.stderr)).into())
}
