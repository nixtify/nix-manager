//! What a file or a folder looked like once, and how to get that back. This is always a new change: what was sent before
//! stays as it is.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

use super::{
    CONFIG, Done, Dots, advance,
    changes::{self, Change, in_place},
    copies::Copies,
    git::{Entry, joined},
};
use crate::{
    engine::{changed::Changed, explain::Problem, live::Live, pull::Commit},
    paths::display,
};

const TAKE_BACK: &str = "Take back";
pub const STEPS: [(&str, &str); 1] = [(TAKE_BACK, "restore")];
/// More of them nobody looks through.
const MOST: usize = 100;

impl Dots {
    /// The commits that have changed a file or a folder, the newest first. The path begins with the name of the program.
    pub fn versions(&self, path: &Path) -> Result<Vec<Commit>> {
        let mut versions = self.repo.log("HEAD", Some(path), MOST)?;
        // Merges that only say which side has won look like one of their sides, and that is in the list already.
        let is_merge = |entry: &&Entry| entry.files.is_empty();
        let family = |entry: &Entry| ["", "^1", "^2"].map(|side| format!("{}{side}", entry.commit.id));
        let merges: Vec<String> = versions.iter().filter(is_merge).flat_map(family).collect();
        if !merges.is_empty() {
            let looks = self.repo.identities(&merges, path)?;
            let mut families = looks.chunks(3);
            versions.retain(|entry| {
                !is_merge(&entry) || families.next().is_some_and(|looks| !looks[1..].contains(&looks[0]))
            });
        }
        Ok(versions.into_iter().map(|entry| entry.commit).collect())
    }

    /// What `take_back` would change.
    pub fn since(&self, commit: &str, path: &Path) -> Result<Vec<Change>> {
        let changes = changes::since(&self.repo, commit, path, &self.repo.loose()?)?;
        Ok(changes.into_iter().map(Change::reversed).collect())
    }

    /// Makes a file or a folder look as it did after a commit.
    pub(super) fn take_back(&self, commit: &str, path: &Path, live: &Live) -> Result<Done> {
        live.step(TAKE_BACK, "Taking back an earlier version");
        // This also makes sure that nothing is half done, because then nobody knows what belongs to what.
        let changes = self.since(commit, path)?;
        if changes.is_empty() {
            return Ok(Done { text: "It looks like that already".into(), ..Done::default() });
        }
        advance::has_room(&self.shared(), changes.iter().map(|change| change.sizes.0 + change.sizes.1))?;
        let copies = Copies::new(&self.copies, "taken back")?;
        for file in self.replaced(&changes) {
            copies.keep(&self.shared().join(&file), &file)?;
        }
        let (back, gone): (Vec<&Change>, Vec<&Change>) =
            changes.iter().partition(|change| change.after.is_some());
        live.has_changed(Changed::Dots);
        for change in &gone {
            let file = self.shared().join(&change.path);
            fs::remove_file(&file).with_context(|| format!("Cannot delete {}", display(&file)))?;
        }
        if !back.is_empty() {
            let files: Vec<PathBuf> =
                back.iter().map(|change| Path::new(CONFIG).join(&change.path)).collect();
            let source = format!("--source={commit}");
            let arguments =
                ["restore", &source, "--worktree", "--pathspec-from-file=-", "--pathspec-file-nul"];
            self.repo.act(live, &arguments, &joined(&files)).map_err(|error| Problem {
                advice: "What was there before is in the folder with the copies.".into(),
                ..Problem::of(&error)
            })?;
        }
        changes.iter().for_each(|change| live.line(change.path.display().to_string(), ""));
        Ok(Done {
            text: format!("{} is as it was then", path.display()),
            is_bad: false,
            copies: copies.folder(),
        })
    }

    /// What is in the place of files that come back or go away. Git does not name what it ignores, and also replaces it.
    fn replaced(&self, changes: &[Change]) -> Vec<PathBuf> {
        let shared = self.shared();
        let places: BTreeSet<&Path> =
            changes.iter().filter_map(|change| in_place(&shared, &change.path)).collect();
        // A folder comes before everything in it, and is kept as a whole.
        let mut replaced: Vec<PathBuf> = Vec::new();
        for place in places {
            if !replaced.last().is_some_and(|last| place.starts_with(last)) {
                replaced.push(place.into());
            }
        }
        replaced
    }
}
