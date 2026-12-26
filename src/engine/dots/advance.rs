//! Moves the branch on to a later commit, which writes files. If Git stops in the middle, for example because the disk is
//! full, it leaves what it has written, and a file that is only half there would be sent as a change of this computer.
//! So there has to be room before, and after a failure everything goes back, except for what somebody has written in the
//! meantime.

use std::{
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt, symlink},
    },
    path::{Path, PathBuf},
};

use anyhow::{Error, Result};

use super::git::{Repo, STAGE, answer, joined, parts, path};
use crate::engine::{changed::Changed, explain::Problem, known, live::Live, run, storage};

/// So much stays free, because Git also writes lists of its own.
const SPARE: u64 = 16 << 20;
/// A disk gives room in parts of this size.
const BLOCK: u64 = 4096;
const LINK: &str = "120000";
const PROGRAM: &str = "100755";

/// A file that is not the same in two commits.
struct Step {
    path: PathBuf,
    /// Nothing where it does not exist.
    before: Option<Version>,
    after: Option<Version>,
}

/// What a file is, and under which name Git has it.
struct Version {
    mode: String,
    id: String,
}

/// What stands in a file, or where a link leads.
#[derive(Debug, PartialEq)]
enum Content {
    File(Vec<u8>),
    Link(Vec<u8>),
}

/// The number of a file, its size, and when something about it has changed. If they are the same, nobody has touched it.
type Look = Option<(u64, u64, [i64; 4])>;

impl Repo {
    /// Moves the branch on to a later commit. Files that are in no commit stay, also those that Git ignores, or nothing
    /// happens.
    pub fn advance(&self, to: &str, live: &Live) -> Result<()> {
        let here = self.line(&["rev-parse", "HEAD"])?;
        let steps = self.steps(&here, to)?;
        self.has_room(&steps)?;
        let looks: Vec<Look> = steps.iter().map(|step| look(&self.folder.join(&step.path))).collect();
        let folders = self.missing_folders(&steps);
        // Without the last one, Git replaces files that it ignores.
        let merge = ["merge", "--quiet", "--ff-only", "--no-autostash", "--no-overwrite-ignore", to];
        let Err(error) = self.act(live, &merge, b"") else {
            live.has_changed(Changed::Dots);
            return Ok(());
        };
        if self.line(&["rev-parse", "HEAD"]).ok() != Some(here) {
            // The files belong to the branch as it is now, so nothing may go back.
            live.has_changed(Changed::Dots);
            return Err(error);
        }
        let touched =
            steps.iter().zip(&looks).filter(|(step, old)| look(&self.folder.join(&step.path)) != **old);
        let touched: Vec<&Step> = touched.map(|(step, _)| step).collect();
        let left = self.go_back(touched, &folders, live);
        if left.is_empty() {
            return Err(error);
        }
        live.has_changed(Changed::Dots);
        Err(not_all_back(&left, &error).into())
    }

    /// Whether the files of a commit have room here.
    pub fn has_room_for(&self, to: &str) -> Result<()> {
        self.has_room(&self.steps("HEAD", to)?)
    }

    fn has_room(&self, steps: &[Step]) -> Result<()> {
        let ids: String =
            steps.iter().filter_map(|step| Some(format!("{}\n", step.after.as_ref()?.id))).collect();
        if ids.is_empty() {
            return Ok(());
        }
        let sizes = self.read(&["cat-file", "--batch-check=%(objectsize)"], ids.as_bytes())?;
        let sizes = String::from_utf8_lossy(&sizes);
        has_room(&self.folder, sizes.lines().filter_map(|size| size.parse().ok()))
    }

    fn steps(&self, from: &str, to: &str) -> Result<Vec<Step>> {
        let ask =
            ["diff", "--raw", "-z", "--no-abbrev", "--no-renames", "--ignore-submodules=all", from, to, "--"];
        let text = self.read(&ask, b"")?;
        let mut parts = parts(&text);
        let mut steps = Vec::new();
        // ":100644 100755 1f2e… 3d4c… M", then the name. A file that is not there has the mode 000000.
        while let (Some(line), Some(name)) = (parts.next(), parts.next()) {
            let line = String::from_utf8_lossy(line);
            let &[before, after, old, new, _] =
                &line.trim_start_matches(':').split(' ').collect::<Vec<_>>()[..]
            else {
                break;
            };
            let version = |mode: &str, id: &str| {
                (mode != "000000").then(|| Version { mode: mode.into(), id: id.into() })
            };
            steps.push(Step { path: path(name), before: version(before, old), after: version(after, new) });
        }
        Ok(steps)
    }

    /// Folders that Git has to make for these files, those inside of others first.
    fn missing_folders(&self, steps: &[Step]) -> Vec<PathBuf> {
        let is_there = |folder: &PathBuf| fs::symlink_metadata(folder).is_ok_and(|data| data.is_dir());
        let new = steps.iter().filter(|step| step.after.is_some());
        let mut folders: Vec<PathBuf> = new
            .flat_map(|step| step.path.ancestors().skip(1))
            .map(|folder| self.folder.join(folder))
            .filter(|folder| !is_there(folder))
            .collect();
        folders.sort_unstable_by(|one, other| other.cmp(one));
        folders.dedup();
        folders
    }

    /// Makes files look as they did before, and says which of them do not.
    fn go_back(&self, touched: Vec<&Step>, folders: &[PathBuf], live: &Live) -> Vec<PathBuf> {
        let does = |step: &Step, what: fn(&Self, &Step) -> Result<bool>| {
            let note = |error: &Error| live.log.line(&format!("{}: {error:#}", step.path.display()));
            what(self, step).inspect_err(note).unwrap_or(false)
        };
        // Everything goes before something comes back. That needs room, and a file can have the name of a folder.
        let (free, mut left): (Vec<&Step>, Vec<&Step>) =
            touched.into_iter().partition(|step| does(step, Self::clear));
        // Only those with nothing in them go.
        folders.iter().for_each(|folder| drop(fs::remove_dir(folder)));
        let (back, open): (Vec<&Step>, Vec<&Step>) =
            free.into_iter().partition(|step| does(step, Self::restore));
        left.extend(open);
        let back: Vec<PathBuf> = back.into_iter().map(|step| step.path.clone()).collect();
        if !back.is_empty() {
            // Perhaps Git has changed its list already.
            if let Err(error) = self.read(&STAGE, &joined(&back)) {
                live.log.line(&format!("{error:#}"));
                live.has_changed(Changed::Dots);
            }
        }
        left.into_iter().map(|step| step.path.clone()).collect()
    }

    /// Takes away what Git has left there. If it is from somebody else and not as it was before, the answer is no.
    fn clear(&self, step: &Step) -> Result<bool> {
        let file = self.folder.join(&step.path);
        let Some(now) = read(&file)? else { return Ok(true) };
        let after = step.after.as_ref().map(|version| self.content(&step.path, version)).transpose()?;
        if !after.is_some_and(|after| now.is_part_of(&after)) {
            return self.is_as_before(step);
        }
        // It moves first, so that nobody can write into it between the last look and the end.
        let away = self.place(&format!("nix-manager-{}", std::process::id()))?;
        fs::rename(&file, &away)?;
        let is_same = read(&away)? == Some(now);
        if !is_same {
            fs::hard_link(&away, &file)?;
        }
        fs::remove_file(&away)?;
        Ok(is_same)
    }

    /// Brings the old version back, but never into the place of another one.
    fn restore(&self, step: &Step) -> Result<bool> {
        let Some(before) = &step.before else { return Ok(true) };
        if self.is_as_before(step)? {
            return Ok(true);
        }
        let file = self.folder.join(&step.path);
        fs::create_dir_all(file.parent().unwrap_or(&self.folder))?;
        self.content(&step.path, before)?.write(&file, before.mode == PROGRAM)?;
        Ok(true)
    }

    fn is_as_before(&self, step: &Step) -> Result<bool> {
        let before = step.before.as_ref().map(|version| self.content(&step.path, version)).transpose()?;
        Ok(read(&self.folder.join(&step.path))? == before)
    }

    /// What Git writes into a file, which can be something else than what it has in a commit.
    fn content(&self, path: &Path, version: &Version) -> Result<Content> {
        if version.mode == LINK {
            return Ok(Content::Link(self.blob(&version.id)?));
        }
        let mut command = self.command(&["cat-file", "--filters"]);
        let name = [b"--path=", path.as_os_str().as_bytes()].concat();
        command.arg(OsStr::from_bytes(&name)).arg(&version.id);
        Ok(Content::File(answer(run::output(command, b"")?)?))
    }
}

/// Whether files of these sizes have room in a folder.
pub fn has_room(folder: &Path, sizes: impl Iterator<Item = u64>) -> Result<()> {
    let left = folder.to_str().and_then(storage::room).map(|disk| disk.left);
    left.map_or(Ok(()), |left| fits(sizes, left).map_err(Error::from))
}

fn fits(sizes: impl Iterator<Item = u64>, left: u64) -> Result<(), Problem> {
    let need: u64 = sizes.map(|size| (size / BLOCK + 1) * BLOCK).sum();
    if need + SPARE <= left {
        return Ok(());
    }
    let (need, left) = (known::size(need), known::size(left));
    Err(Problem::new("The disk with your files has too little room", "Free some space, then try again.")
        .because(format!(
            "The new files need {need}, and only {left} are free. Some of that has to stay free."
        ))
        .after_change())
}

/// Says why it stopped, and what is different now.
fn not_all_back(left: &[PathBuf], error: &Error) -> Problem {
    let cause = Problem::of(error);
    let names: Vec<String> = left.iter().map(|file| file.display().to_string()).collect();
    let reason = format!("{} Some files are not as they were before.", cause.reason);
    let excerpt = format!("{}\n\n{}", names.join("\n"), cause.excerpt);
    Problem::new(cause.title, "Look at the files below before anything is sent.")
        .because(reason.trim())
        .showing(excerpt.trim())
        .after_change()
}

fn look(file: &Path) -> Look {
    let data = fs::symlink_metadata(file).ok()?;
    let times = [data.mtime(), data.mtime_nsec(), data.ctime(), data.ctime_nsec()];
    Some((data.ino(), data.size(), times))
}

/// Nothing where there is no file.
fn read(file: &Path) -> io::Result<Option<Content>> {
    match fs::symlink_metadata(file) {
        Ok(data) if data.is_symlink() => {
            Ok(Some(Content::Link(fs::read_link(file)?.into_os_string().into_encoded_bytes())))
        }
        Ok(data) if data.is_file() => Ok(Some(Content::File(fs::read(file)?))),
        _ => Ok(None),
    }
}

impl Content {
    /// Whether Git was on its way to this version.
    fn is_part_of(&self, whole: &Self) -> bool {
        match (self, whole) {
            (Self::File(now), Self::File(whole)) => whole.starts_with(now),
            (now, whole) => now == whole,
        }
    }

    /// Makes a new file, or nothing at all.
    fn write(&self, file: &Path, is_program: bool) -> io::Result<()> {
        match self {
            Self::Link(to) => symlink(OsStr::from_bytes(to), file),
            Self::File(bytes) => {
                let mode = if is_program { 0o777 } else { 0o666 };
                let mut new = OpenOptions::new().write(true).create_new(true).mode(mode).open(file)?;
                new.write_all(bytes).inspect_err(|_| drop(fs::remove_file(file)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_files_need_room() {
        assert_eq!(fits([].into_iter(), SPARE), Ok(()));
        assert_eq!(fits([1, BLOCK].into_iter(), SPARE + 3 * BLOCK), Ok(()));
        let problem = fits([1, BLOCK].into_iter(), SPARE + 3 * BLOCK - 1).unwrap_err();
        assert_eq!(problem.title, "The disk with your files has too little room");
        assert!(problem.reason.contains("need 12.3 kB, and only 16.8 MB are free"), "{}", problem.reason);
    }
}
