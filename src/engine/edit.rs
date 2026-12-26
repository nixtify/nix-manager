//! Changes to files of the configuration that can be taken back, also if the computer stops in the middle.

use std::{
    fs,
    io::ErrorKind,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::{explain::Problem, known, place};
use crate::{paths, util};

/// One file with its text before and after.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rewrite {
    pub path: PathBuf,
    pub before: String,
    pub after: String,
}

/// Everything that was changed for one order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edit(Vec<Rewrite>);

/// Where it is written down what has to be taken back.
fn note() -> PathBuf {
    paths::state_dir().join("edit.json")
}

impl Edit {
    /// Writes all files, or none of them. `None` if there is nothing to change.
    pub fn make(files: Vec<Rewrite>) -> Result<Option<Self>> {
        Self::make_with(&note(), files)
    }

    fn make_with(note: &Path, mut files: Vec<Rewrite>) -> Result<Option<Self>> {
        files.retain(|file| file.before != file.after);
        if files.is_empty() {
            return Ok(None);
        }
        let edit = Self(files);
        // Comes first, so that nothing is lost if the computer stops right now.
        place::remember(note, &edit)?;
        let written = edit.rewrite(|file| (&file.before, &file.after));
        if matches!(&written, Ok(others) if others.is_empty()) {
            return Ok(Some(edit));
        }
        edit.undo_with(note)?;
        let names = known::names(&written?);
        let problem = Problem::new(format!("Somebody has changed {names} in the meantime"), "Try again.");
        Err(problem.because("That was just now, and it stays as it is.").into())
    }

    /// Puts the old texts back. The answer names the files that stay as they are, because somebody has changed them since.
    pub fn undo(&self) -> Result<Vec<String>> {
        self.undo_with(&note())
    }

    fn undo_with(&self, note: &Path) -> Result<Vec<String>> {
        // The note stays if one of them did not work, so that somebody tries it again.
        let others = self.rewrite(|file| (&file.after, &file.before))?;
        forget(note)?;
        Ok(others)
    }

    /// Goes from one text to the other, and names the files that have none of the two.
    fn rewrite(&self, texts: impl Fn(&Rewrite) -> (&String, &String)) -> Result<Vec<String>> {
        let (mut others, mut result) = (Vec::new(), Ok(()));
        for file in &self.0 {
            let (from, to) = texts(file);
            let name = paths::display(&file.path);
            // One that does not work does not keep the others from it.
            match fs::read_to_string(&file.path) {
                Ok(text) if text == *from => result = result.and(write(&file.path, to)),
                Ok(text) if text == *to => {}
                Err(error) if ![ErrorKind::NotFound, ErrorKind::InvalidData].contains(&error.kind()) => {
                    // Nobody knows what is in it now, so it is not done yet.
                    result = result.and(Err(error).with_context(|| format!("Cannot read {name}")));
                }
                _ => others.push(name),
            }
        }
        result.map(|()| others)
    }

    /// Makes the change once more. The answer names the files that stay as they are, because somebody has changed them
    /// since.
    pub fn redo(&self) -> Result<Vec<String>> {
        self.redo_with(&note())
    }

    fn redo_with(&self, note: &Path) -> Result<Vec<String>> {
        // It is about all files, so that it still is the same change.
        place::remember(note, self)?;
        self.rewrite(|file| (&file.before, &file.after))
    }

    /// The change is there to stay.
    pub fn keep() -> Result<()> {
        forget(&note())
    }

    /// A change that was never finished, because the program or the computer stopped.
    pub fn left_over() -> Option<Self> {
        place::recall(&note())
    }
}

fn forget(note: &Path) -> Result<()> {
    match fs::remove_file(note) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

fn write(path: &Path, text: &str) -> Result<()> {
    // The file can be a link into another folder, and must stay one.
    let path = fs::canonicalize(path).with_context(|| format!("Cannot find {}", paths::display(path)))?;
    let mode = fs::metadata(&path)?.permissions().mode() & 0o777;
    util::write_atomic(&path, text.as_bytes(), mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder with two files, and a change to both.
    fn start(name: &str) -> (PathBuf, PathBuf, Vec<Rewrite>) {
        let folder = std::env::temp_dir().join(format!("nix-manager-edit-{name}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let files = ["one", "two"].map(|name| {
            fs::write(folder.join(name), "old").unwrap();
            Rewrite { path: folder.join(name), before: "old".into(), after: "new".into() }
        });
        (folder.join("note"), folder, files.into())
    }

    fn texts(files: &[Rewrite]) -> Vec<String> {
        files.iter().map(|file| fs::read_to_string(&file.path).unwrap()).collect()
    }

    #[test]
    fn all_files_come_back_after_a_crash() {
        let (note, folder, files) = start("crash");
        fs::set_permissions(&files[0].path, fs::Permissions::from_mode(0o600)).unwrap();
        Edit::make_with(&note, files.clone()).unwrap().unwrap();
        assert_eq!(texts(&files), ["new", "new"]);
        // Nothing but the note is left of the program that made the change.
        let left: Edit = place::recall(&note).unwrap();
        assert!(left.undo_with(&note).unwrap().is_empty());
        assert_eq!(texts(&files), ["old", "old"]);
        assert_eq!(fs::metadata(&files[0].path).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!note.exists());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_somebody_wrote_since_stays() {
        let (note, folder, files) = start("since");
        let edit = Edit::make_with(&note, files.clone()).unwrap().unwrap();
        fs::write(&files[0].path, "mine").unwrap();
        assert_eq!(edit.undo_with(&note).unwrap(), [paths::display(&files[0].path)]);
        assert_eq!(texts(&files), ["mine", "old"]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_somebody_writes_just_before_stays() {
        let (note, folder, files) = start("before");
        fs::write(&files[1].path, "mine").unwrap();
        let error = Edit::make_with(&note, files.clone()).unwrap_err().to_string();
        assert!(error.contains("two in the meantime"), "{error}");
        assert_eq!(texts(&files), ["old", "mine"]);
        assert!(!note.exists());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_cannot_be_read_is_tried_again() {
        let (note, folder, files) = start("unreadable");
        let edit = Edit::make_with(&note, files.clone()).unwrap().unwrap();
        // Rights stop everybody but root, and a folder in its place stops root as well.
        let aside = folder.join("aside");
        fs::rename(&files[0].path, &aside).unwrap();
        fs::create_dir(&files[0].path).unwrap();
        assert!(edit.undo_with(&note).is_err());
        assert_eq!(fs::read_to_string(&files[1].path).unwrap(), "old");
        assert!(note.exists());
        fs::remove_dir(&files[0].path).unwrap();
        fs::rename(&aside, &files[0].path).unwrap();
        assert!(edit.undo_with(&note).unwrap().is_empty());
        assert_eq!(texts(&files), ["old", "old"]);
        assert!(!note.exists());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn once_more() {
        let (note, folder, files) = start("again");
        let edit = Edit::make_with(&note, files.clone()).unwrap().unwrap();
        edit.undo_with(&note).unwrap();
        assert!(edit.redo_with(&note).unwrap().is_empty());
        assert_eq!(texts(&files), ["new", "new"]);
        assert!(note.exists());
        edit.undo_with(&note).unwrap();
        fs::write(&files[0].path, "mine").unwrap();
        assert_eq!(edit.redo_with(&note).unwrap(), [paths::display(&files[0].path)]);
        assert_eq!(texts(&files), ["mine", "new"]);
        // It is still the same change.
        assert_eq!(place::recall::<Edit>(&note).unwrap(), edit);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn all_or_nothing() {
        let (note, folder, mut files) = start("nothing");
        let gone = Rewrite { path: folder.join("gone"), ..files[1].clone() };
        files.push(gone);
        assert!(Edit::make_with(&note, files.clone()).is_err());
        assert_eq!(texts(&files[..2]), ["old", "old"]);
        assert!(!note.exists());
        let same = Rewrite { after: "old".into(), ..files[0].clone() };
        assert_eq!(Edit::make_with(&note, vec![same]).unwrap(), None);
        fs::remove_dir_all(folder).unwrap();
    }
}
