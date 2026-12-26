//! Folders of `~/.config` that several computers share. The command `dots` keeps them in the folder `config` of a Git
//! repository, which is the one of the configuration, and links them back. Everything here also has to be right for the
//! rest of that repository: changes that have nothing to do with the dots are never touched, and never sent without a
//! yes.

mod advance;
mod caution;
mod changes;
mod copies;
mod files;
mod folders;
mod git;
mod lines;
mod moves;
mod sync;
#[cfg(test)]
mod tests;
mod trouble;
mod versions;

use std::{
    env,
    ffi::{OsStr, OsString},
    fmt, fs,
    os::unix::fs::MetadataExt,
    panic::resume_unwind,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

use anyhow::Result;
use serde::{Deserialize, Serialize};

pub use caution::Caution;
pub use changes::{Change, Kind};
pub use files::{File, Files};
pub use folders::{Folder, Standing};
pub use git::{Entry, Repo};
pub use lines::{Piece, Side};
pub use sync::{Direction, Exchange, Traffic, Winner, others};
pub use trouble::explain;
#[cfg(test)]
pub use {changes::Source, folders::Size};

use super::{explain::Problem, live::Live, place, run};
use crate::{paths, util::Cancel};

/// Written by the module of `dots` for NixOS.
const CONF: &str = "/etc/dots.conf";
/// The folder in the repository.
const CONFIG: &str = "config";
/// `dots` leaves larger files out.
const MOST_BYTES: u64 = 5 << 20;
/// How long the server may take if somebody only looks at the page.
const PATIENCE: Duration = Duration::from_secs(20);

/// Where everything is.
#[derive(Clone, Debug)]
pub struct Dots {
    pub repo: Repo,
    /// The folders that `dots` links on every computer.
    pub apps: Vec<String>,
    /// The name that stands in the commits of this computer.
    pub computer: String,
    /// `~/.config`
    config: PathBuf,
    /// This file is there as long as the automatic sync is on.
    switch: PathBuf,
    /// What is replaced goes there.
    pub copies: PathBuf,
    program: OsString,
}

/// All there is to know without asking the server.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// By name, without a difference between large and small letters.
    pub folders: Vec<Folder>,
    pub traffic: Traffic,
    /// Why nothing can be sent or fetched right now.
    pub problem: Option<Problem>,
    pub is_automatic: bool,
    /// When the server was asked for the last time, by whomever.
    pub asked: Option<i64>,
}

/// Something to do. It can be written down and tried again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Order {
    Sync(Exchange),
    /// Takes a folder of this computer into the repository, also `in_spite` of what `Dots::inspect` says.
    Adopt {
        name: OsString,
        in_spite: bool,
    },
    /// Uses a folder of the repository on this computer.
    Link {
        name: OsString,
    },
    /// Makes it a folder of this computer again.
    Release {
        name: OsString,
    },
    /// Makes a file or a folder look as it did after a commit.
    TakeBack {
        path: OsString,
        commit: String,
    },
    /// Switches the automatic sync on or off.
    Automatic(bool),
}

/// What came out of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Done {
    pub text: String,
    /// Whether the text is a warning.
    pub is_bad: bool,
    /// Where the things are that were replaced.
    pub copies: Option<PathBuf>,
}

/// What somebody has to do before an order can work. An error that is about this has it in its context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// Say which version of a file stays, or that something foreign may be sent. The `State` knows what it is about.
    Answer,
    /// Sign in to GitHub.
    Login,
}

impl fmt::Display for Need {
    fn fmt(&self, text: &mut fmt::Formatter) -> fmt::Result {
        text.write_str(match self {
            Self::Answer => "This needs an answer first",
            Self::Login => "This needs a login first",
        })
    }
}

impl Need {
    pub fn of(error: &anyhow::Error) -> Option<Self> {
        error.downcast_ref().copied()
    }

    fn with(self, problem: Problem) -> anyhow::Error {
        anyhow::Error::from(problem).context(self)
    }
}

/// In debug builds, `NIX_MANAGER_DOTS` can name another file.
fn conf() -> PathBuf {
    let other = env::var_os("NIX_MANAGER_DOTS").filter(|_| cfg!(debug_assertions));
    other.map_or_else(|| CONF.into(), PathBuf::from)
}

impl Dots {
    /// Nothing if `dots` is not installed.
    pub fn find() -> Option<Self> {
        let text = fs::read_to_string(conf()).ok()?;
        let own = paths::state_home().join("dots");
        Some(Self {
            repo: Repo::at(place::value(&text, "REPO")?.into()),
            apps: apps(&text),
            computer: fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim().into(),
            config: paths::config_home(),
            switch: own.join("auto-sync"),
            copies: paths::state_dir().join("dots"),
            program: "dots".into(),
        })
    }

    /// The folder with everything that is shared.
    fn shared(&self) -> PathBuf {
        self.repo.folder.join(CONFIG)
    }

    pub fn is_automatic(&self) -> bool {
        self.switch.exists()
    }

    pub fn state(&self) -> State {
        let ((traffic, problem), folders) = thread::scope(|scope| {
            let folders = scope.spawn(|| folders::read(self));
            (Traffic::read(&self.repo), folders.join().unwrap_or_else(|panic| resume_unwind(panic)))
        });
        let mut state =
            State { folders, traffic, problem, is_automatic: self.is_automatic(), asked: self.asked() };
        state.count(self);
        state
    }

    /// When Git has asked the server for the last time.
    fn asked(&self) -> Option<i64> {
        Some(fs::metadata(self.repo.place("FETCH_HEAD").ok()?).ok()?.mtime())
    }

    /// Asks the server what is new, and changes nothing here. `state` knows about it then.
    pub fn ask(&self) -> Result<()> {
        self.repo.fetch_within(&self.repo.branch()?.name, PATIENCE)
    }

    /// `dots` switches the automatic sync off at the first conflict, and tells only those who look at that moment. This
    /// finds out when it was. It is the reason why it is off as long as there still is a conflict, and an old story
    /// after that.
    pub fn gave_up(&self) -> Option<i64> {
        if self.is_automatic() {
            return None;
        }
        let mut command = Command::new("journalctl");
        command.args(["--user", "--unit=dots-sync.service", "--output=short-unix", "--quiet", "--no-pager"]);
        command.args(["--lines=200"]);
        run::clean(&mut command);
        gave_up(&run::read_within(command, Duration::from_secs(3)).ok()?)
    }

    /// How a file has changed, for a view with colors. Nothing if it is not made of lines or is very large.
    pub fn lines(&self, change: &Change) -> Result<Option<Vec<Piece>>> {
        lines::read(&self.repo, change)
    }
}

impl State {
    /// Writes down what is on its way next to each folder.
    fn count(&mut self, dots: &Dots) {
        let changes =
            |list: &[Change], name: &OsStr| list.iter().filter(|change| change.app() == name).count();
        for change in &self.traffic.waiting {
            let is_known = self.folders.iter().any(|folder| folder.name == change.app());
            // A single file next to the folders has no folder.
            if !is_known && change.path.iter().count() > 1 {
                self.folders.push(Folder::new(dots, change.app(), Standing::Coming));
            }
        }
        for folder in &mut self.folders {
            folder.unsent = changes(&self.traffic.unsent, &folder.name);
            folder.waiting = changes(&self.traffic.waiting, &folder.name);
        }
        self.folders.sort_by_cached_key(|folder| folder.name.to_string_lossy().to_lowercase());
    }
}

impl Order {
    /// What a job for it is called.
    pub fn title(&self) -> String {
        match self {
            Self::Sync(order) => match order.direction {
                Direction::Get => "Getting the dots".into(),
                Direction::Send => "Sending the dots".into(),
                Direction::Both => "Syncing the dots".into(),
            },
            Self::Adopt { name, .. } => format!("Taking {} into the dots", name.display()),
            Self::Link { name } => format!("Using {} from the dots", name.display()),
            Self::Release { name } => format!("Leaving {} out of the dots", name.display()),
            Self::TakeBack { path, .. } => format!("Taking back {}", path.display()),
            Self::Automatic(is_on) => {
                format!("Switching the automatic sync {}", if *is_on { "on" } else { "off" })
            }
        }
    }

    pub fn steps(&self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Sync(order) if order.direction == Direction::Get => &sync::GET_STEPS,
            Self::Sync(_) => &sync::SEND_STEPS,
            Self::Adopt { .. } => &moves::ADOPT_STEPS,
            Self::Link { .. } => &moves::LINK_STEPS,
            Self::Release { .. } => &moves::RELEASE_STEPS,
            Self::TakeBack { .. } => &versions::STEPS,
            Self::Automatic(_) => &moves::SWITCH_STEPS,
        }
    }

    pub fn run(&self, dots: &Dots, live: &Live, cancel: &Cancel) -> Result<Done> {
        sync::no_link(&dots.repo)?;
        match self {
            Self::Sync(order) => sync::run(dots, order, live, cancel),
            Self::Adopt { name, in_spite } => dots.adopt(name, *in_spite, live, cancel),
            Self::Link { name } => dots.link(name, live),
            Self::Release { name } => dots.release(name, live),
            Self::TakeBack { path, commit } => dots.take_back(commit, Path::new(path), live),
            Self::Automatic(is_on) => dots.automate(*is_on, live),
        }
    }
}

fn apps(conf: &str) -> Vec<String> {
    place::value(conf, "APPS").unwrap_or_default().split_whitespace().map(str::to_string).collect()
}

/// Finds the last time that `dots` said so in its log, where each line begins with the seconds since 1970.
fn gave_up(log: &str) -> Option<i64> {
    let line = log.lines().rev().find(|line| line.contains("auto-sync switched off"))?;
    line.split('.').next()?.parse().ok()
}
