//! Where something goes before it is replaced, so that nothing is ever lost. Nobody deletes these copies.

use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result};

use crate::{engine::run, util};

/// A folder for the copies of one job. It is only made once there is something to put into it.
pub struct Copies(PathBuf);

impl Copies {
    /// `what` says why they were made: "2026-12-25T20-14-51 taken back".
    pub fn new(root: &Path, what: &str) -> Result<Self> {
        let time = now()?.replace(':', "-");
        let name = format!("{} {what}", time.get(..19).unwrap_or(&time));
        let names = (1..).map(|number| if number == 1 { name.clone() } else { format!("{name} {number}") });
        let mut folders = names.map(|name| root.join(name));
        Ok(Self(folders.find(|folder| !folder.exists()).context("There is no room for copies")?))
    }

    /// Keeps a file or a folder as it is now.
    pub fn keep(&self, from: &Path, name: &Path) -> Result<()> {
        copy(from, &self.place(name)?)
    }

    /// Moves a file or a folder here.
    pub fn take(&self, from: &Path, name: &Path) -> Result<()> {
        move_to(from, &self.place(name)?)
    }

    /// Moves it back.
    pub fn give_back(&self, name: &Path, to: &Path) -> Result<()> {
        move_to(&self.0.join(name), to)
    }

    pub fn write(&self, name: &Path, bytes: &[u8]) -> Result<()> {
        util::write_atomic(&self.place(name)?, bytes, 0o600)
    }

    fn place(&self, name: &Path) -> Result<PathBuf> {
        let place = self.0.join(name);
        let parent = place.parent().unwrap_or(&self.0);
        fs::DirBuilder::new().recursive(true).mode(0o700).create(parent)?;
        Ok(place)
    }

    /// The folder, if there is something in it.
    pub fn folder(self) -> Option<PathBuf> {
        self.0.exists().then_some(self.0)
    }
}

/// Copies a file or a folder with everything that belongs to it. `to` must not exist yet.
pub fn copy(from: &Path, to: &Path) -> Result<()> {
    let mut command = Command::new("cp");
    command.args(["--archive", "--reflink=auto", "--no-target-directory", "--"]).args([from, to]);
    run::clean(&mut command);
    run::read(command).map(drop).with_context(|| format!("Cannot copy {}", crate::paths::display(from)))
}

/// `mv` also knows what to do if the other place is on another disk.
fn move_to(from: &Path, to: &Path) -> Result<()> {
    let mut command = Command::new("mv");
    command.args(["--no-target-directory", "--"]).args([from, to]);
    run::clean(&mut command);
    run::read(command).map(drop).with_context(|| format!("Cannot move {}", crate::paths::display(from)))
}

/// "2026-12-25T20:14:51+00:00", as `dots` writes it.
pub fn now() -> Result<String> {
    let mut command = Command::new("date");
    command.arg("--iso-8601=seconds");
    run::clean(&mut command);
    Ok(run::read(command)?.trim().into())
}
