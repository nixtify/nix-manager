//! Files of the configuration that this program may change. A line at their top says so, and nothing else is ever touched.
//! This finds those of this computer, reads them, and collects how they look after a change.

use std::{
    collections::{BTreeMap, BTreeSet, btree_map},
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result};

use super::{
    ahead,
    edit::Rewrite,
    explain::Problem,
    place::Place,
    run::{self, git},
    syntax,
};
use crate::paths;

/// Longer than any such file that a person made.
const LONGEST: u64 = 1 << 20;
/// Words of configurations that take in every file they find, so that no file has to be named.
const TAKES_ALL: [&str; 3] = ["import-tree", "readDir", "listFilesRecursive"];

/// How to start with a first file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Proposal {
    pub file: PathBuf,
    /// The place in the configuration, such as `hosts/desk/programs.nix`.
    pub name: String,
    /// What it begins with.
    pub text: String,
    /// What somebody has to write into a file next to it, because the configuration belongs to them.
    pub line: String,
    /// There is such a file already, so only the line is missing.
    pub is_made: bool,
}

/// The files of this computer with this line at their top, by their places in the configuration, and whether anything
/// leads to each of them. Those of this computer alone come last.
pub fn find(place: &Place, mark: &str, was_built: impl Fn(&str) -> bool) -> Vec<(String, bool)> {
    let read = |name: String| read(&name, &place.folder.join(&name)).ok().map(|text| (name, text));
    let texts: Vec<(String, String)> = place.nix_files().into_iter().filter_map(read).collect();
    let flake = fs::read_to_string(place.folder.join("flake.nix")).unwrap_or_default();
    let is_ours = |name: &str, text: &str| {
        syntax::has_mark(mark, text) && (was_built(name) || !is_of_another(place, &flake, name))
    };
    let mut names: Vec<&String> =
        texts.iter().filter(|(name, text)| is_ours(name, text)).map(|(name, _)| name).collect();
    names.sort_by_key(|name| (is_own(place, name), name.matches('/').count(), *name));
    let takes_all = texts.iter().any(|(_, text)| TAKES_ALL.iter().any(|word| text.contains(word)));
    let named: BTreeSet<PathBuf> = if names.is_empty() {
        BTreeSet::new()
    } else {
        let folder = |name: &str| place.folder.join(name).parent().map(Path::to_path_buf);
        let named = |(name, text): &(String, String)| Some(ahead::named_files(text, &folder(name)?));
        texts.iter().filter_map(named).flatten().collect()
    };
    let is_named = |name: &str| {
        let path = place.folder.join(name);
        named.contains(&path)
            || path.ends_with("default.nix") && path.parent().is_some_and(|folder| named.contains(folder))
    };
    names.into_iter().map(|name| (name.clone(), takes_all || was_built(name) || is_named(name))).collect()
}

/// What the running system says about a file. The configuration can be a folder in something larger, and Nix sees all of
/// it.
pub fn of_system<'a, T>(known: &'a BTreeMap<String, T>, name: &str) -> Option<&'a T> {
    known.iter().find(|(own, _)| Path::new(own).ends_with(name)).map(|(_, about)| about)
}

/// Whether it stands in a folder with the name of this computer.
pub fn is_own(place: &Place, name: &str) -> bool {
    Path::new(name).components().any(|part| part == Component::Normal(place.host.as_ref()))
}

/// Whether it belongs to another computer. The folder of this one is next to the other one then.
fn is_of_another(place: &Place, flake: &str, name: &str) -> bool {
    let is_other = |folder: &Path| {
        let own = folder.with_file_name(&place.host);
        let other = folder.file_name().unwrap_or_default().to_string_lossy();
        let is_next = !other.is_empty() && *other != *place.host && place.folder.join(own).is_dir();
        // A folder with what all of them share can be next to it as well. The flake calls only computers by their name.
        is_next && (is_called(flake, &other) || !is_called(flake, &place.host))
    };
    !is_own(place, name) && Path::new(name).ancestors().skip(1).any(is_other)
}

/// Whether a text of Nix has this name in it, other than as a part of a path.
fn is_called(text: &str, name: &str) -> bool {
    let is_part = |letter: char| letter.is_alphanumeric() || "_-/".contains(letter);
    let code = text.lines().filter(|line| !line.trim_start().starts_with('#'));
    code.flat_map(|line| line.split(|letter| !is_part(letter))).any(|word| word == name)
}

/// Finds a file in the configuration. A change could name anything, and the file can be a link to anywhere.
pub fn locate(place: &Place, name: &str) -> Result<PathBuf, Problem> {
    let path = fs::canonicalize(place.folder.join(name)).map_err(|_| {
        let advice = "Somebody has moved or deleted it in the meantime.";
        Problem::new(format!("{name} is missing"), advice)
    })?;
    if fs::canonicalize(&place.folder).is_ok_and(|folder| path.starts_with(folder)) {
        return Ok(path);
    }
    let advice = format!("Only files in {} are read and changed.", paths::display(&place.folder));
    Err(Problem::new(format!("{name} is outside of the configuration"), advice))
}

pub fn read(name: &str, path: &Path) -> Result<String, Problem> {
    let is_file = fs::metadata(path).is_ok_and(|data| data.is_file() && data.len() <= LONGEST);
    let text = if is_file { fs::read_to_string(path) } else { Err(ErrorKind::InvalidData.into()) };
    text.map_err(|error| Problem::new(format!("{name} cannot be read"), error.to_string()))
}

/// Files as they would be after some changes. Nothing is written yet.
#[derive(Default)]
pub struct Texts(BTreeMap<PathBuf, Rewrite>);

impl Texts {
    /// The text of a file as it is by now, to change it. Two names can lead to the same file.
    pub fn of(&mut self, place: &Place, name: &str) -> Result<&mut String, Problem> {
        let path = locate(place, name)?;
        let file = match self.0.entry(path.clone()) {
            btree_map::Entry::Occupied(file) => file.into_mut(),
            btree_map::Entry::Vacant(file) => {
                let before = read(name, &path)?;
                if fs::metadata(&path).is_ok_and(|data| data.permissions().readonly()) {
                    let advice = "Somebody has protected this file. Nothing was written.";
                    return Err(Problem::new(format!("{name} is read only"), advice));
                }
                file.insert(Rewrite { path, after: before.clone(), before })
            }
        };
        Ok(&mut file.after)
    }

    pub fn files(self) -> Vec<Rewrite> {
        self.0.into_values().collect()
    }
}

impl Proposal {
    /// A computer with a folder of its own gets a file of its own.
    pub fn of(place: &Place, made: Option<String>, name: &str, text: String) -> Self {
        let own =
            |name: &String| Path::new(name).parent().is_some_and(|folder| folder.ends_with(&place.host));
        let folder = || {
            let mut names = place.nix_files();
            names.sort_by_key(|name| (name.matches('/').count(), !name.ends_with("default.nix")));
            let folder = names.iter().find(|name| own(name)).and_then(|name| Path::new(name).parent());
            folder.map(Path::to_path_buf).unwrap_or_default()
        };
        let is_made = made.is_some();
        let name = made.unwrap_or_else(|| folder().join(name).display().to_string());
        let file = place.folder.join(&name);
        let short = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let line = format!("imports = [ ./{short} ];");
        Self { is_made: is_made || file.exists(), file, name, text, line }
    }

    /// Makes the file and tells Git about it, because Nix does not see it otherwise. That is no commit.
    pub fn make(&self, place: &Place) -> Result<()> {
        let shown = paths::display(&self.file);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&self.file)
            .with_context(|| format!("Cannot make {shown}"))?;
        let made = file
            .write_all(self.text.as_bytes())
            .map_err(Into::into)
            .and_then(|()| if place.is_git() { tell_git(place, &self.file) } else { Ok(()) });
        if made.is_err() {
            fs::remove_file(&self.file)?;
        }
        made
    }
}

/// A plain `git add`. A file that is only marked with `-N` would stop every pull that has to put changes aside.
fn tell_git(place: &Place, file: &Path) -> Result<()> {
    let mut command = git(&place.folder, &["add", "--"]);
    command.arg(file);
    run::read(command).map(drop).map_err(|error| {
        let title = format!("Git does not take {}", paths::display(file));
        Problem::new(title, "Look at the state of the folder with “git status”, then try again.")
            .because("Nix would not see it, so it was not made.")
            .showing(error.to_string())
            .into()
    })
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::util::Scratch;

    #[test]
    fn files_of_this_computer() {
        const MARK: &str = "# nix-manager: things";
        let scratch = Scratch::new("marked");
        let place = Place { folder: scratch.0.clone(), host: "desk".into() };
        let write = |name: &str, text: &str| {
            fs::create_dir_all(place.folder.join(name).parent().unwrap()).unwrap();
            fs::write(place.folder.join(name), text).unwrap();
        };
        write("flake.nix", "{ desk = make ./hosts/desk ./hosts/common; lap = make ./hosts/lap; }");
        for name in ["hosts/desk/default.nix", "hosts/lap/default.nix", "hosts/common/a.nix", "lone.nix"] {
            write(name, &format!("{MARK}\n{{ }}\n"));
        }
        write("other.nix", &format!("{{ }}\n{MARK}\n"));
        let found = |was_built: &str| {
            let found = find(&place, MARK, |name| name == was_built);
            found.into_iter().map(|(name, is_used)| format!("{name} {is_used}")).collect::<Vec<_>>()
        };
        // Nothing leads to two of them, and one is only named as a folder.
        let common = "hosts/common/a.nix false";
        assert_eq!(found(""), ["lone.nix false", common, "hosts/desk/default.nix true"]);
        assert_eq!(
            found("hosts/lap/default.nix"),
            ["lone.nix false", common, "hosts/lap/default.nix true", "hosts/desk/default.nix true"]
        );
        let known = BTreeMap::from([("nested/hosts/desk/default.nix".to_string(), 1)]);
        assert_eq!(of_system(&known, "hosts/desk/default.nix"), Some(&1));
        assert_eq!(of_system(&known, "sk/default.nix"), None);

        // A flake that does not say who is a computer does not say that a folder is for all of them.
        let is_other = |flake: &str, name: &str| is_of_another(&place, flake, name);
        assert!(is_other("{ }", "hosts/common/a.nix") && is_other("{ }", "hosts/lap/more/a.nix"));
        assert!(!is_other("{ }", "hosts/desk/a.nix") && !is_other("{ }", "lone.nix"));
    }

    #[test]
    fn only_files_of_the_configuration() {
        let scratch = Scratch::new("outside");
        let place = Place { folder: scratch.0.clone(), host: "desk".into() };
        fs::create_dir(place.folder.join("hosts")).unwrap();
        symlink("/etc/hostname", place.folder.join("link.nix")).unwrap();
        for (name, text) in [
            ("/etc/passwd", "outside of the configuration"),
            ("link.nix", "outside of the configuration"),
            ("none.nix", "missing"),
        ] {
            let error = locate(&place, name).unwrap_err().title;
            assert!(error.ends_with(text), "{error}");
        }
        assert!(read("hosts", &place.folder.join("hosts")).is_err());
    }
}
