//! The folders of `~/.config`, and what they have to do with the repository.

use std::{
    collections::{BTreeMap, VecDeque},
    ffi::{OsStr, OsString},
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use super::{Caution, Dots};

/// How long all folders together may be measured, and how many things are counted in one. Whoever has a browser in
/// there does not want to wait for it.
const PATIENCE: Duration = Duration::from_millis(150);
const MOST: usize = 6000;
/// Folders that are measured at the same time.
const THREADS: usize = 4;

/// Where a folder is, and whether this computer uses the one in the repository.
#[derive(Clone, Debug, PartialEq)]
pub enum Standing {
    /// It is in the repository, and `~/.config` leads there.
    Linked,
    /// It is in the repository, but this computer has nothing under this name.
    Unused,
    /// It is in the repository, and this computer has one of its own.
    Double,
    /// Only this computer has it.
    Here,
    /// The server has it, and it was not fetched yet.
    Coming,
    /// `~/.config` leads into the repository, but the folder is not there any more. An earlier version has it.
    Gone,
    /// It is a link to another place.
    Elsewhere { to: PathBuf, is_broken: bool, is_in_repository: bool },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Size {
    pub bytes: u64,
    pub files: usize,
    /// If not, there is more than this.
    pub is_all: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub name: OsString,
    pub standing: Standing,
    /// Whether it is in the list of `dots`, so that every computer links it.
    pub is_managed: bool,
    /// Whether this computer uses the one in the folder of the repository, but Git leaves out everything in it.
    pub is_ignored: bool,
    pub size: Size,
    /// When a file in it was changed for the last time.
    pub changed: Option<i64>,
    /// Why it is better left out.
    pub cautions: Vec<Caution>,
    /// Files with changes that the others do not have, and files with changes that are not here yet.
    pub unsent: usize,
    pub waiting: usize,
}

/// All folders that are here, in no order.
pub fn read(dots: &Dots) -> Vec<Folder> {
    let mut standings: BTreeMap<OsString, Standing> = BTreeMap::new();
    for place in [dots.shared(), dots.config.clone()] {
        for (name, data) in entries(&place, Path::new("")) {
            // Single files cannot be linked by `dots`.
            if data.is_dir() || data.is_symlink() {
                let name = name.into_os_string();
                standings.extend(standing(dots, &name).map(|standing| (name, standing)));
            }
        }
    }
    let names: Vec<(OsString, Standing)> = standings.into_iter().collect();
    // If Git does not answer, the page says that in another place.
    let known = dots.repo.known_folders().ok();
    let is_ignored = |folder: &Folder| {
        let is_known = known.as_ref().is_none_or(|known| known.contains(&folder.name));
        folder.standing == Standing::Linked && folder.size.files > 0 && !is_known
    };
    let (next, found) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    let until = Instant::now() + PATIENCE;
    thread::scope(|scope| {
        for _ in 0..THREADS.min(names.len()) {
            scope.spawn(|| {
                while let Some((name, standing)) = names.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let mut folder = Folder::new(dots, name, standing.clone()).measure(dots, until);
                    folder.is_ignored = is_ignored(&folder);
                    found.lock().unwrap_or_else(|broken| broken.into_inner()).push(folder);
                }
            });
        }
    });
    found.into_inner().unwrap_or_else(|broken| broken.into_inner())
}

/// Where a folder stands. Nothing if there is none.
pub fn standing(dots: &Dots, name: &OsStr) -> Option<Standing> {
    let (own, shared) = (dots.config.join(name), dots.shared().join(name));
    // For every folder in its list, `dots` makes an empty one. That is none yet.
    let is_in_repository = entries(&shared, Path::new("")).next().is_some();
    let data = fs::symlink_metadata(&own).ok();
    let Some(data) = data else { return is_in_repository.then_some(Standing::Unused) };
    if !data.is_symlink() {
        return match (is_in_repository, data.is_dir()) {
            (true, _) => Some(Standing::Double),
            (false, true) => Some(Standing::Here),
            (false, false) => None,
        };
    }
    let to = fs::read_link(&own).ok()?;
    let target = fs::canonicalize(&own).ok();
    if to == shared || (target.is_some() && target == fs::canonicalize(&shared).ok()) {
        return Some(if shared.is_dir() { Standing::Linked } else { Standing::Gone });
    }
    // Links to single files are nothing for `dots`.
    let is_file = target.as_ref().is_some_and(|target| !target.is_dir());
    (!is_file || is_in_repository).then_some(Standing::Elsewhere {
        to,
        is_broken: target.is_none(),
        is_in_repository,
    })
}

impl Folder {
    pub fn new(dots: &Dots, name: &OsStr, standing: Standing) -> Self {
        Self { is_managed: dots.apps.iter().any(|app| name == app.as_str()), ..Self::plain(name, standing) }
    }

    /// Without anything that is known about it.
    pub fn plain(name: impl Into<OsString>, standing: Standing) -> Self {
        Self {
            name: name.into(),
            standing,
            is_managed: false,
            is_ignored: false,
            size: Size { is_all: true, ..Size::default() },
            changed: None,
            cautions: Vec::new(),
            unsent: 0,
            waiting: 0,
        }
    }

    /// Finds out how large it is and what speaks against sharing it, as far as names say that.
    pub fn measure(mut self, dots: &Dots, until: Instant) -> Self {
        let place = match self.standing {
            Standing::Linked | Standing::Unused => dots.shared().join(&self.name),
            Standing::Here | Standing::Double => dots.config.join(&self.name),
            Standing::Coming | Standing::Gone | Standing::Elsewhere { .. } => return self,
        };
        self.cautions.extend(Caution::of_program(&self.name.to_string_lossy()));
        // What is at the top says the most, so it comes first.
        let mut waiting = VecDeque::from([PathBuf::new()]);
        let mut seen = 0;
        while let Some(inside) = waiting.pop_front() {
            for (path, data) in entries(&place, &inside) {
                seen += 1;
                if seen > MOST || Instant::now() > until {
                    self.size.is_all = false;
                    if seen > MOST {
                        Caution::Endless.add_to(&mut self.cautions);
                    }
                    return self;
                }
                if let Some(caution) = Caution::of_entry(&path, data.file_type(), data.len()) {
                    caution.add_to(&mut self.cautions);
                }
                if data.is_dir() {
                    if !path.ends_with(".git") {
                        waiting.push_back(path);
                    }
                    continue;
                }
                if data.is_symlink()
                    && fs::read_link(place.join(&path)).is_ok_and(|to| to.starts_with("/nix/store"))
                {
                    Caution::FromNix(path).add_to(&mut self.cautions);
                }
                self.size.files += 1;
                self.size.bytes += data.len();
                self.changed = self.changed.max(Some(data.mtime()));
            }
        }
        self.cautions.sort();
        self
    }
}

/// What is right inside of `inside`, seen from `folder`. Links are not followed, and what cannot be read is left out.
pub fn entries(folder: &Path, inside: &Path) -> impl Iterator<Item = (PathBuf, fs::Metadata)> {
    let entries = fs::read_dir(folder.join(inside)).into_iter().flatten().flatten();
    entries.filter_map(move |entry| Some((inside.join(entry.file_name()), entry.metadata().ok()?)))
}
