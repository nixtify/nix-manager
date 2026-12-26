//! What is in a folder: its files, and who has changed each of them last.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use super::{
    CONFIG, Dots,
    folders::{Folder, Standing, entries},
};
use crate::engine::pull::Commit;

/// Nobody looks through more files or commits than that.
const MOST: usize = 500;

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    /// Seen from the folder.
    pub path: PathBuf,
    pub bytes: u64,
    /// When it was changed for the last time.
    pub time: i64,
    /// The commit that did it, if there is one.
    pub by: Option<Commit>,
    /// It is in a folder of the repository, but Git leaves it out, so nobody else gets it.
    pub is_ignored: bool,
}

/// By name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Files {
    pub list: Vec<File>,
    /// If not, there are more.
    pub is_all: bool,
}

impl Dots {
    /// The files of a folder: those in the repository, or those of this computer where it has its own.
    pub fn files(&self, folder: &Folder) -> Files {
        let is_shared = matches!(folder.standing, Standing::Linked | Standing::Unused);
        let place = if is_shared { self.shared() } else { self.config.clone() }.join(&folder.name);
        let name = Path::new(&folder.name);
        let mut by = if is_shared { self.last_changes(name) } else { HashMap::new() };
        let ignored = if is_shared { self.repo.ignored(name).unwrap_or_default() } else { HashSet::new() };
        let mut files = BTreeMap::new();
        let mut waiting = VecDeque::from([PathBuf::new()]);
        while let Some(inside) = waiting.pop_front() {
            for (path, data) in entries(&place, &inside) {
                if data.is_dir() {
                    // The files of a repository inside of this one are its own business.
                    waiting.extend((!path.ends_with(".git")).then_some(path));
                    continue;
                }
                if files.len() == MOST {
                    return Files { list: files.into_values().collect(), is_all: false };
                }
                let is_ignored = path.ancestors().any(|place| ignored.contains(place));
                // The last commit of one that was let go says nothing about the file that is here.
                let by = by.remove(&path).filter(|_| !is_ignored);
                // Git writes a file anew when it gets it, which is not when somebody changed it.
                let time = by.as_ref().map_or(data.mtime(), |commit| commit.time);
                files.insert(path.clone(), File { path, bytes: data.len(), time, by, is_ignored });
            }
        }
        Files { list: files.into_values().collect(), is_all: true }
    }

    /// The last commit for each file of a folder.
    fn last_changes(&self, name: &Path) -> HashMap<PathBuf, Commit> {
        let mut last = HashMap::new();
        for entry in self.repo.log("HEAD", Some(name), MOST).unwrap_or_default() {
            for file in &entry.files {
                if let Ok(file) = file.strip_prefix(Path::new(CONFIG).join(name)) {
                    last.entry(file.to_path_buf()).or_insert_with(|| entry.commit.clone());
                }
            }
        }
        last
    }
}
