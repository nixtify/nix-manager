//! Changes to files of the configuration that can be taken back, also if the computer stops in the middle.

use std::{
    fs,
    io::ErrorKind,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::place;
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
        for file in &edit.0 {
            if let Err(error) = write(&file.path, &file.after) {
                edit.undo_with(note)?;
                return Err(error);
            }
        }
        Ok(Some(edit))
    }

    /// Puts the old texts back. The answer names the files that stay as they are, because somebody has changed them since.
    pub fn undo(&self) -> Result<Vec<String>> {
        self.undo_with(&note())
    }

    fn undo_with(&self, note: &Path) -> Result<Vec<String>> {
        let (mut others, mut result) = (Vec::new(), Ok(()));
        for file in &self.0 {
            match fs::read_to_string(&file.path) {
                Ok(text) if text == file.after => {
                    let written = write(&file.path, &file.before);
                    // One that does not work does not keep the others from it.
                    result = result.and(written);
                }
                Ok(text) if text == file.before => {}
                _ => others.push(paths::display(&file.path)),
            }
        }
        // The note stays if one of them did not work, so that the next start tries it again.
        result?;
        forget(note)?;
        Ok(others)
    }

    /// Makes the change once more, unless somebody has changed one of the files since.
    pub fn redo(self) -> Result<()> {
        self.redo_with(&note())
    }

    fn redo_with(self, note: &Path) -> Result<()> {
        let is_old = |file: &Rewrite| fs::read_to_string(&file.path).is_ok_and(|text| text == file.before);
        if self.0.iter().all(is_old) {
            Self::make_with(note, self.0)?;
        }
        Ok(())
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
    fn once_more() {
        let (note, folder, files) = start("again");
        let edit = Edit::make_with(&note, files.clone()).unwrap().unwrap();
        edit.undo_with(&note).unwrap();
        edit.clone().redo_with(&note).unwrap();
        assert_eq!(texts(&files), ["new", "new"]);
        assert!(note.exists());
        edit.undo_with(&note).unwrap();
        fs::write(&files[0].path, "mine").unwrap();
        edit.redo_with(&note).unwrap();
        assert_eq!(texts(&files), ["mine", "old"]);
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
