//! Files that are not the same in two places: here and in a commit, or in two commits.

use std::{
    collections::{BTreeMap, HashMap},
    ffi::OsStr,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use anyhow::Result;

use super::{
    CONFIG, MOST_BYTES,
    git::{Entry, LARGE, Loose, Repo, halves, parts, path},
};
use crate::engine::pull::Commit;

/// Where the text of a file is.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// In Git, under this name.
    Blob(String),
    /// The file as it is now.
    File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Added,
    Changed,
    Removed,
}

/// One file with a version before and after. Without one of them, it did not exist then.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// Seen from the folder with all configurations, so it begins with the name of the program.
    pub path: PathBuf,
    pub before: Option<Source>,
    pub after: Option<Source>,
    /// How many lines came and went. Nothing for files that are not made of lines, or are too large to look at.
    pub lines: Option<(usize, usize)>,
    /// Bytes before and after.
    pub sizes: (u64, u64),
    /// Who changed it last, for changes that come from a commit.
    pub by: Option<Commit>,
    /// When that was.
    pub time: Option<i64>,
    /// It is larger than `dots` allows, and stays here.
    pub is_too_large: bool,
    /// Git was told to forget it and ignores it, but it is still here.
    pub is_kept: bool,
}

impl Change {
    pub fn kind(&self) -> Kind {
        match (&self.before, &self.after) {
            (None, _) => Kind::Added,
            (_, None) => Kind::Removed,
            _ => Kind::Changed,
        }
    }

    /// The name of the program that it belongs to.
    pub fn app(&self) -> &OsStr {
        self.path.iter().next().unwrap_or_default()
    }

    /// The same change in the other direction.
    pub fn reversed(self) -> Self {
        Self {
            before: self.after,
            after: self.before,
            lines: self.lines.map(|(came, went)| (went, came)),
            sizes: (self.sizes.1, self.sizes.0),
            ..self
        }
    }
}

/// What is different from a commit now, below a path. `loose` are all files that are in no commit.
pub fn since(repo: &Repo, commit: &str, below: &Path, loose: &Loose) -> Result<Vec<Change>> {
    let mut changes = if loose.new.is_empty() {
        compare(repo, commit, None, below)?
    } else {
        compare(&*repo.aware_of(&loose.new)?, commit, None, below)?
    };
    let shared = repo.folder.join(CONFIG);
    for change in &mut changes {
        let data = fs::symlink_metadata(shared.join(&change.path));
        change.is_kept = change.after.is_none()
            && data.as_ref().is_ok_and(|data| !data.is_dir())
            && in_place(&shared, &change.path) == Some(&change.path);
        change.time = data.ok().map(|data| data.mtime());
        change.is_too_large =
            change.sizes.1 > MOST_BYTES && loose.dots.contains(&Path::new(CONFIG).join(&change.path));
    }
    Ok(changes)
}

/// What stands in the place of a file: something with its name, or a link or a file where one of its folders should be.
pub fn in_place<'a>(folder: &Path, file: &'a Path) -> Option<&'a Path> {
    let mut places: Vec<&Path> = file.ancestors().filter(|place| *place != Path::new("")).collect();
    places.reverse();
    for place in places {
        let data = fs::symlink_metadata(folder.join(place)).ok()?;
        if place == file || !data.is_dir() {
            return Some(place);
        }
    }
    None
}

/// What is different between two commits, and who did it. `log` has the commits on the way.
pub fn between(repo: &Repo, one: &str, other: &str, log: &[Entry]) -> Result<Vec<Change>> {
    let mut changes = compare(repo, one, Some(other), Path::new(""))?;
    let mut by: HashMap<&Path, &Commit> = HashMap::new();
    for entry in log {
        for file in &entry.files {
            by.entry(file.strip_prefix(CONFIG).unwrap_or(file)).or_insert(&entry.commit);
        }
    }
    for change in &mut changes {
        change.by = by.get(&*change.path).map(|commit| (*commit).clone());
        change.time = change.by.as_ref().map(|commit| commit.time);
    }
    Ok(changes)
}

/// Compares two commits, or a commit with the files as they are now.
fn compare(repo: &Repo, one: &str, other: Option<&str>, below: &Path) -> Result<Vec<Change>> {
    let ask = |how: &str, but: &[PathBuf]| {
        let start = ["diff", how, "-z", "--no-abbrev", "--no-renames", "--no-ext-diff", "--no-textconv"];
        let mut arguments = [&start[..], &["--ignore-submodules=all", one]].concat();
        arguments.extend(other);
        repo.read_below(&arguments, below, but)
    };
    let mut changes: BTreeMap<PathBuf, Change> = BTreeMap::new();
    let text = ask("--raw", &[])?;
    let mut parts = parts(&text);
    // A line about both versions, then the name.
    while let (Some(line), Some(name)) = (parts.next(), parts.next()) {
        let line = String::from_utf8_lossy(line);
        let &[_, _, before, after, state] = &line.split(' ').collect::<Vec<_>>()[..] else { break };
        let is_unknown = |id: &str| id.bytes().all(|byte| byte == b'0');
        let source = |id: &str| if is_unknown(id) { Source::File } else { Source::Blob(id.into()) };
        let change = Change {
            before: (state != "A").then(|| source(before)),
            after: (state != "D").then(|| source(after)),
            path: below_config(name),
            lines: None,
            sizes: (0, 0),
            by: None,
            time: None,
            is_too_large: false,
            is_kept: false,
        };
        changes.insert(change.path.clone(), change);
    }
    if changes.is_empty() {
        return Ok(Vec::new());
    }
    weigh(repo, &mut changes)?;
    // Git would read a file of many gigabytes to the end, only to say that it is not made of lines.
    let is_large = |change: &&Change| change.sizes.0.max(change.sizes.1) > LARGE;
    let large: Vec<PathBuf> = changes.values().filter(is_large).map(|change| change.path.clone()).collect();
    for (came, rest) in self::parts(&ask("--numstat", &large)?).filter_map(halves) {
        let Some((went, name)) = halves(rest) else { continue };
        if let Some(change) = changes.get_mut(&below_config(name)) {
            change.lines = came.parse().ok().zip(went.parse().ok());
        }
    }
    Ok(changes.into_values().collect())
}

fn below_config(name: &[u8]) -> PathBuf {
    let path = path(name);
    path.strip_prefix(CONFIG).map(Path::to_path_buf).unwrap_or(path)
}

/// Finds out how large all versions are.
fn weigh(repo: &Repo, changes: &mut BTreeMap<PathBuf, Change>) -> Result<()> {
    let versions = changes.values().flat_map(|change| [&change.before, &change.after]);
    let ids: String = versions
        .filter_map(|source| if let Some(Source::Blob(id)) = source { Some(format!("{id}\n")) } else { None })
        .collect();
    let answer = if ids.is_empty() {
        Vec::new()
    } else {
        repo.read(&["cat-file", "--batch-check=%(objectsize)"], ids.as_bytes())?
    };
    let answer = String::from_utf8_lossy(&answer);
    let mut sizes = answer.lines().map(|line| line.parse().unwrap_or(0));
    for change in changes.values_mut() {
        let file = repo.folder.join(CONFIG).join(&change.path);
        let mut size = |source: &Option<Source>| match source {
            None => 0,
            Some(Source::Blob(_)) => sizes.next().unwrap_or(0),
            Some(Source::File) => fs::symlink_metadata(&file).map_or(0, |data| data.len()),
        };
        change.sizes = (size(&change.before), size(&change.after));
    }
    Ok(())
}
