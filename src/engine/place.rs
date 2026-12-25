//! Where the configuration is, and what state its folder is in.

use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};

use super::run::{self, git};
use crate::paths;

const CONF: &str = "/etc/nxctl.conf";

/// The folder with `flake.nix`, and which of its computers this one is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    pub folder: PathBuf,
    pub host: String,
}

impl Place {
    /// What the settings say, else what the system says about itself, else the usual folder.
    pub fn find(folder: &str, host: &str) -> Option<Self> {
        let (told_folder, told_host) = fs::read_to_string(CONF).map(|text| parse(&text)).unwrap_or_default();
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
        self.folder.join(".git").exists()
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
        let mut hasher = DefaultHasher::new();
        if self.is_git() {
            let without_lock = ["--", ".", ":(exclude)flake.lock"];
            for command in [
                vec!["rev-parse", "HEAD:./"],
                [&["diff", "HEAD", "--no-ext-diff", "--binary"][..], &without_lock].concat(),
            ] {
                run::read(git(&self.folder, &command)).unwrap_or_default().hash(&mut hasher);
            }
        } else {
            newest(&self.folder, 0).hash(&mut hasher);
        }
        self.host.hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    }

    /// Files that Nix will not see until Git knows about them.
    pub fn unknown_files(&self) -> Vec<String> {
        let list = ["ls-files", "--others", "--exclude-standard", "--", "*.nix", "*.toml"];
        run::read(git(&self.folder, &list)).unwrap_or_default().lines().map(str::to_string).collect()
    }

    pub fn check_conflicts(&self) -> Result<()> {
        if self.is_git() {
            let files = run::read(git(&self.folder, &["diff", "--name-only", "--diff-filter=U"]))?;
            if let Some(file) = files.lines().next() {
                bail!("{file} has a conflict that has to be solved first");
            }
        }
        Ok(())
    }
}

/// Without Git, the times of the files have to do.
fn newest(folder: &Path, depth: usize) -> Vec<(PathBuf, Option<std::time::SystemTime>)> {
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

    #[test]
    fn quoted_values() {
        let some = |text: &str| Some(text.to_string());
        assert_eq!(parse("REPO='/home/a b/it'\\''s'\nHOST=desk\n"), (some("/home/a b/it's"), some("desk")));
        assert_eq!(parse("REPO=\"/x\"\n"), (some("/x"), None));
    }
}
