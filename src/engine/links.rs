//! Links into the store, such as the `result` that a build leaves in a project. As long as one of them is there, Nix
//! keeps everything that the build needs. To let go of a build is to remove its links, and never anything else.

use std::{
    ffi::CString,
    fs, io,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::{explain::Problem, run, store::STORE};
use crate::paths;

/// All links that keep the same thing: those that lead to one build, or those of one development shell. It only goes if
/// none of them is left.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Link {
    /// What a build has made, or the folder that a shell is for.
    pub target: String,
    pub places: Vec<PathBuf>,
    /// When the newest of them was made, in seconds since 1970. Nothing if nobody may know.
    pub made: Option<i64>,
    /// Whether somebody made them with a build and can remove them. Others belong to programs that may miss them.
    pub can_go: bool,
}

impl Link {
    /// The project whose development shell this is.
    pub fn shell(&self) -> Option<&Path> {
        shell(self.places.first()?)
    }

    /// The place that says most about it: the project of a shell, or the first of the links.
    pub fn place(&self) -> Option<&Path> {
        self.shell().or_else(|| self.places.first().map(PathBuf::as_path))
    }
}

/// The project that has this link for its development shell. `direnv` keeps many links for one of them.
pub fn shell(place: &Path) -> Option<&Path> {
    place.ancestors().skip(1).find(|folder| folder.ends_with(".direnv"))?.parent()
}

/// Looks at the links that Nix knows for this target.
pub fn read(target: &str, places: &[&str]) -> Link {
    let places: Vec<PathBuf> = places.iter().map(PathBuf::from).collect();
    let made = |place: &PathBuf| Some(place.symlink_metadata().ok()?.mtime());
    Link {
        target: target.into(),
        made: places.iter().filter_map(made).max(),
        can_go: places.iter().all(|place| is_result(place) && is_ours(place)),
        places,
    }
}

/// "result", and "result-man" for another part of the same build.
fn is_result(place: &Path) -> bool {
    let name = place.file_name().unwrap_or_default().as_bytes();
    name == b"result" || name.starts_with(b"result-")
}

/// A link can be removed by whoever may change the folder that it is in.
fn is_ours(place: &Path) -> bool {
    let folder = place.parent().and_then(|folder| CString::new(folder.as_os_str().as_bytes()).ok());
    // SAFETY: The path ends with a zero.
    folder.is_some_and(|folder| unsafe { libc::access(folder.as_ptr(), libc::W_OK) } == 0)
}

/// Links that are gone, and what it takes to have them again.
#[derive(Clone, Debug, PartialEq)]
pub struct Removed {
    pub link: Link,
    /// Each with the time when it was made.
    places: Vec<(PathBuf, i64)>,
}

/// Removes the links. If one of them is something else by now, all of them stay.
pub fn remove(link: &Link) -> Result<Removed> {
    let mut places = Vec::new();
    for place in &link.places {
        let shown = paths::display(place);
        let data = place.symlink_metadata().with_context(|| format!("{shown} is not there any more"))?;
        let leads =
            fs::read_link(place).is_ok_and(|to| to.starts_with(STORE) && to == Path::new(&link.target));
        if !data.is_symlink() || !leads {
            bail!(Problem::new(format!("{shown} is something else by now"), "Nothing was removed"));
        }
        places.push((place.clone(), data.mtime()));
    }
    let mut removed = Removed { link: link.clone(), places: Vec::new() };
    for (place, time) in places {
        if let Err(error) = fs::remove_file(&place) {
            // Without all of them, nothing would become free.
            let _ = removed.put_back();
            return Err(error).with_context(|| format!("Cannot remove {}", paths::display(&place)));
        }
        removed.places.push((place, time));
    }
    Ok(removed)
}

impl Removed {
    /// Makes the links again, as old as they were. That only works until somebody cleans up.
    pub fn put_back(&self) -> Result<()> {
        self.put_back_with(register)
    }

    fn put_back_with(&self, register: impl Fn(&Path, &str) -> Result<()>) -> Result<()> {
        if !Path::new(&self.link.target).exists() {
            bail!("The build is gone, somebody has cleaned up");
        }
        for (place, time) in &self.places {
            if place.symlink_metadata().is_ok() {
                bail!("There is something new at {}", paths::display(place));
            }
            register(place, &self.link.target)?;
            // Nobody misses it if only the time is wrong.
            let _ = set_time(place, *time);
        }
        Ok(())
    }
}

/// Makes a link and tells Nix about it. Nix forgets those that are gone as soon as it looks.
fn register(place: &Path, target: &str) -> Result<()> {
    let mut command = Command::new("nix-store");
    command.arg("--add-root").arg(place).args(["--realise", target]);
    run::clean(&mut command);
    run::read(command).map(drop)
}

/// Sets when a link was made, and leaves what it leads to alone.
fn set_time(place: &Path, time: i64) -> io::Result<()> {
    let place = CString::new(place.as_os_str().as_bytes())?;
    let time = libc::timespec { tv_sec: time, tv_nsec: 0 };
    // SAFETY: The path ends with a zero, and there are two times as the call wants it.
    let result = unsafe {
        libc::utimensat(libc::AT_FDCWD, place.as_ptr(), [time, time].as_ptr(), libc::AT_SYMLINK_NOFOLLOW)
    };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::util::Scratch;

    #[test]
    fn a_shell_belongs_to_its_project() {
        let shell = |place: &str| read(TARGET, &[place]).shell().map(Path::to_path_buf);
        assert_eq!(shell("/srv/tool/.direnv/flake-inputs/a-source"), Some("/srv/tool".into()));
        assert_eq!((shell("/srv/tool/result"), shell("/srv/.direnv")), (None, None));
    }

    const TARGET: &str = "/nix/store/00qyr7b83jxs7chgnazgzlncj36812jr-tool-1.0";

    fn linked(folder: &Path, names: &[&str]) -> Link {
        let places: Vec<String> =
            names.iter().map(|name| folder.join(name).to_string_lossy().into_owned()).collect();
        read(TARGET, &places.iter().map(String::as_str).collect::<Vec<_>>())
    }

    #[test]
    fn only_results_can_go() {
        let folder = Scratch::new("links-kinds");
        let can_go = |names: &[&str]| linked(&folder.0, names).can_go;
        assert!(can_go(&["result"]) && can_go(&["result", "result-man"]));
        // A program may need its own link, and then removing the other one brings nothing.
        assert!(!can_go(&["engine"]) && !can_go(&["result", "engine"]) && !can_go(&["results"]));
        assert!(!read(TARGET, &["/nowhere/result"]).can_go);
    }

    #[test]
    fn a_link_goes_and_comes_back() {
        let folder = Scratch::new("links-back");
        for name in ["result", "result-man"] {
            symlink(TARGET, folder.0.join(name)).unwrap();
            set_time(&folder.0.join(name), 1_000_000).unwrap();
        }
        let link = linked(&folder.0, &["result", "result-man"]);
        assert_eq!(link.made, Some(1_000_000));
        let mut removed = remove(&link).unwrap();
        assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 0);

        // Without the build there is nothing to lead to.
        assert!(removed.put_back_with(|_, _| panic!("this must not be asked for")).is_err());
        removed.link.target = folder.0.to_string_lossy().into_owned();
        removed.put_back_with(|place, _| Ok(symlink(TARGET, place)?)).unwrap();
        assert_eq!(linked(&folder.0, &["result", "result-man"]), link);
        // What has come in the meantime is not touched.
        assert!(removed.put_back_with(|_, _| panic!("there is something already")).is_err());
    }

    #[test]
    fn anything_else_stays() {
        let folder = Scratch::new("links-else");
        let path = |name: &str| folder.0.join(name);
        symlink(TARGET, path("result")).unwrap();
        fs::write(path("result-file"), "mine").unwrap();
        fs::create_dir(path("result-folder")).unwrap();
        symlink(&folder.0, path("result-elsewhere")).unwrap();
        symlink(format!("{TARGET}-new"), path("result-newer")).unwrap();
        for name in ["result-file", "result-folder", "result-elsewhere", "result-newer", "result-gone"] {
            assert!(remove(&linked(&folder.0, &["result", name])).is_err(), "{name}");
        }
        assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 5);
    }
}
