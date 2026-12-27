//! Where the configuration is, and what state its folder is in.

use std::{
    collections::{BTreeSet, HashSet},
    fs,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};

use super::{
    ahead,
    explain::Problem,
    known,
    run::{self, git},
};
use crate::{paths, util::Fingerprint};

/// Where the module for NixOS writes down the place, and where other programs do that.
const TOLD: [&str; 2] = ["/etc/nix-manager/place", "/etc/nxctl.conf"];
/// Where `nh` and others look for a flake.
const VARIABLES: [&str; 2] = ["NH_FLAKE", "FLAKE"];

/// The folder with `flake.nix`, and which of its computers this one is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    pub folder: PathBuf,
    pub host: String,
}

impl Place {
    /// What the settings say, else what the system says about itself, else the usual folder.
    pub fn find(folder: &str, host: &str) -> Option<Self> {
        let told = TOLD.iter().find_map(|file| fs::read_to_string(file).ok()).map(|text| parse(&text));
        let named = || VARIABLES.iter().find_map(|name| flake(&std::env::var(name).ok()?));
        let (told_folder, told_host) = told.or_else(named).unwrap_or_default();
        let given = |text: &str| (!text.trim().is_empty()).then(|| text.trim().to_string());
        let folder = given(folder).or(told_folder).map(|folder| paths::expand(&folder)).or_else(|| {
            Path::new("/etc/nixos/flake.nix").exists().then(|| fs::canonicalize("/etc/nixos").ok())?
        })?;
        let host = given(host)
            .or(told_host)
            .or_else(|| fs::read_to_string("/proc/sys/kernel/hostname").ok().and_then(|name| given(&name)))?;
        folder.join("flake.nix").is_file().then_some(Self { folder, host })
    }

    pub fn lock(&self) -> PathBuf {
        self.folder.join("flake.lock")
    }

    pub fn is_git(&self) -> bool {
        // Nix looks for it in the same way, so the configuration can be a folder in something larger.
        self.folder.ancestors().any(|folder| folder.join(".git").exists())
    }

    /// How Nix is told what to build, seen from the folder.
    pub fn system(&self) -> String {
        format!(".#nixosConfigurations.\"{}\".config.system.build.toplevel", self.host)
    }

    pub fn nix(&self, arguments: &[&str]) -> std::process::Command {
        let mut command = run::nix(arguments);
        command.current_dir(&self.folder);
        command
    }

    /// Changes whenever something changes that a build would see. The lock file is left out, because every update
    /// brings one of its own.
    pub fn fingerprint(&self) -> String {
        let mut sum = Fingerprint::default().with(&self.host);
        if let Some((commit, changes)) = self.is_git().then(|| self.git_state()).flatten() {
            return sum.with(commit).with(changes).to_string();
        }
        for (path, time) in newest(&self.folder, 0) {
            let time = time.and_then(|time| time.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
            sum = sum.with(path.as_os_str().as_bytes()).with(time.as_nanos().to_le_bytes());
        }
        sum.to_string()
    }

    /// What the last commit has in it, and what is different since. The whole repository counts, because files next to
    /// the folder can be a part of it. `None` if there is no commit yet.
    fn git_state(&self) -> Option<(String, String)> {
        let read = |command: &[&str]| run::read(git(&self.folder, command)).ok();
        let diff = ["diff", "HEAD", "--no-ext-diff", "--binary", "--", ":/", ":(exclude)flake.lock"];
        Some((read(&["rev-parse", "HEAD^{tree}"])?, read(&diff)?))
    }

    /// Files that Nix will not see until Git knows about them.
    pub fn unknown_files(&self) -> Vec<String> {
        let list = ["ls-files", "--others", "--exclude-standard", "--", "*.nix"];
        run::read(git(&self.folder, &list)).unwrap_or_default().lines().map(str::to_string).collect()
    }

    /// Files that the configuration names and that are there, but that Git does not know, so that Nix does not find
    /// them.
    pub fn missing_files(&self) -> Vec<String> {
        if !self.is_git() {
            return Vec::new();
        }
        let Ok(list) = run::read(git(&self.folder, &["ls-files", "-z"])) else { return Vec::new() };
        let tracked: HashSet<PathBuf> =
            list.split_terminator('\0').map(|name| self.folder.join(name)).collect();
        // Everything below a submodule is known by its folder only, and has rules of its own.
        let is_known = |path: &Path| path.ancestors().any(|path| tracked.contains(path));
        let mut wanted = BTreeSet::from([self.folder.join("flake.nix")]);
        for path in tracked.iter().filter(|path| path.extension().is_some_and(|end| end == "nix")) {
            if let (Ok(text), Some(folder)) = (fs::read_to_string(path), path.parent()) {
                wanted.extend(ahead::named_files(&text, folder));
            }
        }
        let wanted =
            wanted.into_iter().map(|path| if path.is_dir() { path.join("default.nix") } else { path });
        let missing: BTreeSet<PathBuf> = wanted.filter(|path| path.is_file() && !is_known(path)).collect();
        let name = |path: &PathBuf| Some(path.strip_prefix(&self.folder).ok()?.display().to_string());
        missing.iter().filter_map(name).collect()
    }

    /// All files of the configuration that hold Nix, by their places in it. New ones that Git does not know yet are
    /// among them.
    pub fn nix_files(&self) -> Vec<String> {
        if !self.is_git() {
            let files = newest(&self.folder, 0).into_iter().map(|(path, _)| path);
            let files = files.filter(|path| path.extension().is_some_and(|end| end == "nix"));
            let name = |path: PathBuf| Some(path.strip_prefix(&self.folder).ok()?.to_str()?.to_string());
            return files.filter_map(name).collect();
        }
        let list = ["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "*.nix"];
        let list = run::read(git(&self.folder, &list)).unwrap_or_default();
        // Git also names those that somebody has just deleted.
        let is_there = |name: &&str| self.folder.join(name).exists();
        list.split_terminator('\0').filter(is_there).map(str::to_string).collect()
    }

    pub fn check_conflicts(&self) -> Result<()> {
        if !self.is_git() {
            return Ok(());
        }
        let list = run::read(git(&self.folder, &["ls-files", "--unmerged"]))?;
        // "100644 ce01362 1\tname", once for each side.
        let mut files: Vec<String> =
            list.lines().filter_map(|line| Some(line.split_once('\t')?.1.to_string())).collect();
        files.dedup();
        if files.is_empty() {
            return Ok(());
        }
        let title = match files.as_slice() {
            [one] => format!("{one} has a conflict"),
            _ => format!("{} files have a conflict", files.len()),
        };
        Err(Problem::new(title, "Decide which lines stay, then run “git add” for each file.")
            .because(format!("Git could not bring two versions of {} together.", known::names(&files)))
            .after_change()
            .into())
    }
}

/// Without Git, the times of the files have to do.
fn newest(folder: &Path, depth: usize) -> Vec<(PathBuf, Option<SystemTime>)> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() && !path.is_symlink() && depth < 8 {
            found.extend(newest(&path, depth + 1));
        } else if path.file_name().is_some_and(|name| name != "flake.lock") {
            found.push((path, entry.metadata().and_then(|data| data.modified()).ok()));
        }
    }
    found.sort();
    found
}

/// The folder with the configuration, and the name of the computer in it.
fn parse(text: &str) -> (Option<String>, Option<String>) {
    (value(text, "REPO"), value(text, "HOST"))
}

/// The same from a flake that somebody has named, such as `/home/me/nixos#desk`. It can also be one on a server, and then
/// it says nothing about this computer.
fn flake(text: &str) -> Option<(Option<String>, Option<String>)> {
    let (folder, host) = text.trim().split_once('#').unwrap_or((text.trim(), ""));
    let folder = folder.strip_prefix("path:").unwrap_or(folder);
    let path = paths::expand(folder);
    let is_here = path.is_absolute() && path.join("flake.nix").is_file();
    is_here.then(|| (Some(folder.into()), (!host.is_empty()).then(|| host.into())))
}

/// Reads `KEY=value` as a shell would. These files are generated, so nothing else is in them.
pub fn value(text: &str, key: &str) -> Option<String> {
    let line = text.lines().rev().find_map(|line| line.trim().strip_prefix(key)?.strip_prefix('='))?;
    let line = line.trim();
    let plain = match line.strip_prefix('\'').and_then(|line| line.strip_suffix('\'')) {
        Some(quoted) => quoted.replace("'\\''", "'"),
        None => line.trim_matches('"').to_string(),
    };
    (!plain.is_empty()).then_some(plain)
}

/// The folder where the program keeps what it finds out again if it is lost.
pub fn cache(name: &str) -> PathBuf {
    paths::cache_dir().join(name)
}

/// Reads something that was found out before.
pub fn recall<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

pub fn remember<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    let text = serde_json::to_vec(value).context("Cannot write this down")?;
    crate::util::write_atomic(path, &text, 0o600)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::Scratch;

    #[test]
    fn quoted_values() {
        let some = |text: &str| Some(text.to_string());
        assert_eq!(parse("REPO='/home/a b/it'\\''s'\nHOST=desk\n"), (some("/home/a b/it's"), some("desk")));
        assert_eq!(parse("REPO=\"/x\"\n"), (some("/x"), None));
        assert_eq!(parse("HOST=''\nREPO=/x\n"), (some("/x"), None));
    }

    #[test]
    fn a_flake_with_a_name() {
        let scratch = Scratch::new("named-flake");
        let folder = scratch.0.display().to_string();
        assert_eq!(flake(&folder), None);
        fs::write(scratch.0.join("flake.nix"), "{ }").unwrap();
        assert_eq!(flake(&folder), Some((Some(folder.clone()), None)));
        let named = Some((Some(folder.clone()), Some("desk".to_string())));
        assert_eq!(
            (flake(&format!("{folder}#desk")), flake(&format!("path:{folder}#desk"))),
            (named.clone(), named)
        );
        assert_eq!((flake("github:somebody/nixos#desk"), flake("")), (None, None));
    }

    #[test]
    fn every_change_that_a_build_would_see() {
        let scratch = Scratch::new("fingerprint");
        let place = Place { folder: scratch.0.join("config"), host: "desk".into() };
        fs::create_dir_all(&place.folder).unwrap();
        let mut seen = vec![place.fingerprint()];
        let mut is_new = |name: &str, text: &str| {
            // Without a commit, only the times of the files tell.
            std::thread::sleep(std::time::Duration::from_millis(20));
            fs::write(place.folder.join(name), text).unwrap();
            let now = place.fingerprint();
            let is_new = !seen.contains(&now);
            seen.push(now);
            is_new
        };
        let git = |command: &[&str]| run::read(git(&scratch.0, command)).unwrap();
        assert!(is_new("flake.nix", "1"));
        git(&["init", "-q"]);
        git(&["add", "."]);
        assert!(is_new("flake.nix", "2") && is_new("flake.nix", "3"));
        git(&["add", "."]);
        git(&["-c", "user.name=a", "-c", "user.email=a", "commit", "-qm", "a"]);
        assert!(is_new("flake.nix", "4") && !is_new("flake.lock", "new"));
        // Something next to the folder can be a part of it.
        fs::write(scratch.0.join("shared.nix"), "1").unwrap();
        git(&["add", "shared.nix"]);
        assert!(is_new("../shared.nix", "2") && !is_new("../shared.nix", "2"));
    }

    #[test]
    fn files_that_git_does_not_know() {
        let scratch = Scratch::new("unknown-files");
        let folder = scratch.0.join("config");
        fs::create_dir_all(folder.join("users")).unwrap();
        let place = Place { folder: folder.clone(), host: "desk".into() };
        let write = |name: &str, text: &str| fs::write(folder.join(name), text).unwrap();
        write("flake.nix", "{ imports = [ ./host.nix ./users ]; }");
        write("host.nix", "{ imports = [ ./disk.nix ./gone.nix ]; }");
        write("disk.nix", "{ }");
        write("users/default.nix", "{ }");
        write("notes.nix", "nobody needs this");
        assert!(!place.is_git() && place.missing_files().is_empty());
        // The configuration can be a folder in something larger.
        run::read(git(&scratch.0, &["init", "-q"])).unwrap();
        assert!(place.is_git());
        assert_eq!(place.missing_files(), ["flake.nix"]);
        run::read(git(&folder, &["add", "flake.nix", "host.nix"])).unwrap();
        assert_eq!(place.missing_files(), ["disk.nix", "users/default.nix"]);
        run::read(git(&folder, &["add", "."])).unwrap();
        assert!(place.missing_files().is_empty());
        assert!(place.check_conflicts().is_ok());
    }
}
