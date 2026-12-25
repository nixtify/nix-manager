//! Takes a folder into the repository, uses one from there, and leaves one out again. Whatever is replaced is kept.

use std::{
    ffi::OsStr,
    fs,
    os::unix::fs::symlink,
    path::{Component, Path},
    process::Command,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};

use super::{
    CONFIG, Caution, Done, Dots,
    caution::look_closer,
    copies::{Copies, copy},
    folders::{self, Folder, Standing},
};
use crate::{
    engine::{
        changed::Changed,
        explain::{ASK_FOR_HELP, Problem},
        live::Live,
        run,
    },
    paths::display,
    util::Cancel,
};

/// How long the names in a folder are looked at, for somebody who wants to know everything.
const PATIENCE: Duration = Duration::from_secs(1);

const LOOK: &str = "Look";
const TAKE: &str = "Take in";
const LINK: &str = "Link";
const LEAVE: &str = "Leave out";
const SWITCH: &str = "Switch";
pub const ADOPT_STEPS: [(&str, &str); 2] = [(LOOK, "search"), (TAKE, "plus")];
pub const LINK_STEPS: [(&str, &str); 1] = [(LINK, "link")];
pub const RELEASE_STEPS: [(&str, &str); 1] = [(LEAVE, "minus")];
pub const SWITCH_STEPS: [(&str, &str); 1] = [(SWITCH, "refresh")];

impl Dots {
    /// Everything that speaks against sharing a folder, also what is written in its files. That can take a second.
    pub fn inspect(&self, name: &OsStr, cancel: &Cancel) -> Vec<Caution> {
        let folder = Folder::new(self, name, Standing::Here);
        let mut cautions = folder.measure(self, Instant::now() + PATIENCE).cautions;
        look_closer(&self.config.join(name), &mut cautions, cancel);
        cautions.sort();
        cautions
    }

    /// Moves a folder of this computer into the repository. One that is there already is replaced. `in_spite` says that
    /// somebody knows what `inspect` has found.
    pub(super) fn adopt(&self, name: &OsStr, in_spite: bool, live: &Live, cancel: &Cancel) -> Result<Done> {
        live.step(LOOK, "Looking at what is in it");
        let shown = name.display();
        let (own, shared) = (self.config.join(name), self.shared().join(name));
        let standing = self.standing(name)?;
        if !matches!(standing, Standing::Here | Standing::Double) || !own.is_dir() {
            return Err(Problem::new(
                format!("“{shown}” is no folder of this computer"),
                format!("Look at {}.", display(&own)),
            )
            .because("Either it is in the repository already, or it is no folder at all.")
            .after_change()
            .into());
        }
        let cautions = self.inspect(name, cancel);
        cancel.check()?;
        if cautions.contains(&Caution::OwnRepository("".into())) {
            return Err(Problem::new(
                format!("“{shown}” is a Git repository of its own"),
                "Take it in as a source of your configuration instead, or delete the folder “.git” in it.",
            )
            .because("Git would only note that it is there, and send none of its files.")
            .after_change()
            .into());
        }
        if !cautions.is_empty() && !in_spite {
            let reasons: Vec<String> = cautions.iter().map(Caution::text).collect();
            return Err(Problem::new(
                format!("“{shown}” is better left out"),
                "If you want to share it all the same, say so on the page Dots.",
            )
            .because("Not everything in it is for other computers.")
            .showing(reasons.join("\n"))
            .after_change()
            .into());
        }

        live.step(TAKE, format!("Taking in {shown}"));
        // `dots adopt` deletes the folder before the link is there. If that stops half way, nobody knows what is left.
        let (copies, old) = (Copies::new(&self.copies, "taken in")?, Path::new("repository").join(name));
        // An empty folder is nothing that anybody misses.
        if fs::remove_dir(&shared).is_err() && standing == Standing::Double {
            copies.take(&shared, &old)?;
        }
        if let Err(error) = copy(&own, &shared) {
            let _ = fs::remove_dir_all(&shared);
            if standing == Standing::Double {
                copies.give_back(&old, &shared).inspect_err(|_| live.has_changed(Changed::Dots))?;
            }
            return Err(Problem::new(format!("“{shown}” could not be taken in"), ASK_FOR_HELP)
                .because("Not all of its files could be copied. The folder is still where it was before.")
                .showing(format!("{error:#}"))
                .into());
        }
        live.has_changed(Changed::Dots);
        self.lead_to_repository(name, &copies, live)?;
        let rest = if self.apps.iter().any(|app| name == app.as_str()) {
            ""
        } else {
            ". Add it to the list of dots in your configuration, so that the others use it as well"
        };
        Ok(Done {
            text: format!("{shown} is in the repository now{rest}"),
            copies: copies.folder(),
            is_bad: false,
        })
    }

    /// Lets this computer use a folder of the repository. If it has one of its own, that one is kept as a copy.
    pub(super) fn link(&self, name: &OsStr, live: &Live) -> Result<Done> {
        live.step(LINK, format!("Linking {}", name.display()));
        let own = self.config.join(name);
        let copies = Copies::new(&self.copies, "replaced")?;
        let refused = |what: &str, reason: String, advice: &str| {
            Err(Problem::new(format!("“{}” {what}", name.display()), advice)
                .because(reason)
                .after_change()
                .into())
        };
        match self.standing(name)? {
            Standing::Linked => {}
            // A link with nothing behind it is in nobody's way.
            Standing::Unused
            | Standing::Double
            | Standing::Elsewhere { is_broken: true, is_in_repository: true, .. } => {
                self.lead_to_repository(name, &copies, live)?;
            }
            Standing::Elsewhere { to, .. } => {
                let reason = format!("{} leads to {}.", display(&own), display(&to));
                return refused("is a link to another place", reason, "Remove this link first.");
            }
            Standing::Coming => {
                let reason = "Another computer has sent it in the meantime.".into();
                return refused("is not here yet", reason, "Get what is new first.");
            }
            Standing::Here | Standing::Gone => {
                let reason = format!("There is nothing in {}/{CONFIG}.", display(&self.repo.folder));
                return refused("is not in the repository", reason, "Take it in on a computer that has it.");
            }
        }
        Ok(Done {
            text: format!("This computer uses {} from the repository now", name.display()),
            copies: copies.folder(),
            is_bad: false,
        })
    }

    /// Puts a link into the place of what is there now, which goes into the copies.
    fn lead_to_repository(&self, name: &OsStr, copies: &Copies, live: &Live) -> Result<()> {
        let (own, old) = (self.config.join(name), Path::new(name));
        fs::create_dir_all(&self.config)?;
        let is_there = own.symlink_metadata().is_ok();
        if is_there {
            copies.take(&own, old)?;
        }
        let made = symlink(self.shared().join(name), &own);
        if made.is_err() && is_there {
            copies.give_back(old, &own).inspect_err(|_| live.has_changed(Changed::Dots))?;
        }
        made.with_context(|| format!("Cannot make the link {}", display(&own)))?;
        live.has_changed(Changed::Dots);
        Ok(())
    }

    /// Gives this computer a folder of its own again. The others keep theirs. If nobody else has it, it leaves the
    /// repository.
    pub(super) fn release(&self, name: &OsStr, live: &Live) -> Result<Done> {
        live.step(LEAVE, format!("Leaving out {}", name.display()));
        let (own, shared) = (self.config.join(name), self.shared().join(name));
        if self.standing(name)? != Standing::Linked {
            return Err(Problem::new(
                format!("“{}” does not come from the repository", name.display()),
                "Look at the list of folders again. Something has changed in the meantime.",
            )
            .because("So there is nothing to leave out.")
            .after_change()
            .into());
        }
        // The copy is complete before anything else happens.
        let names = (1..100).map(|number| format!(".{}.new-{number}", name.display()));
        let mut places = names.map(|name| self.config.join(name));
        let new = places.find(|place| !place.exists()).context("There is no room for a copy")?;
        copy(&shared, &new).inspect_err(|_| drop(fs::remove_dir_all(&new)))?;
        fs::remove_file(&own).with_context(|| format!("Cannot remove the link {}", display(&own)))?;
        if let Err(error) = fs::rename(&new, &own) {
            symlink(&shared, &own).inspect_err(|_| live.has_changed(Changed::Dots))?;
            return Err(error)
                .with_context(|| format!("Cannot put a folder into the place of {}", display(&own)));
        }
        live.has_changed(Changed::Dots);
        let text = if self.is_shared(name) {
            format!("{} belongs to this computer alone now. The others still have theirs", name.display())
        } else {
            fs::remove_dir_all(&shared)?;
            format!("{} is out of the repository again", name.display())
        };
        Ok(Done { text, ..Done::default() })
    }

    /// Whether a folder is in a commit, here or on the server. If Git does not answer, it is.
    fn is_shared(&self, name: &OsStr) -> bool {
        let there = self.repo.branch().ok().and_then(|branch| branch.there);
        let is_in = |commit: &str| {
            self.repo.tree(commit, &Path::new(CONFIG).join(name)).map_or(true, |files| !files.is_empty())
        };
        is_in("HEAD") || there.is_some_and(|there| is_in(&there))
    }

    /// Switches the automatic sync of `dots` on or off.
    pub(super) fn automate(&self, is_on: bool, live: &Live) -> Result<Done> {
        live.step(SWITCH, "Switching the automatic sync");
        let said = self.tell(if is_on { "on" } else { "off" }, live)?;
        if self.is_automatic() != is_on {
            return Err(Problem::new("The automatic sync did not listen", ASK_FOR_HELP)
                .because("“dots” was told, but nothing is different.")
                .showing(said)
                .into());
        }
        Ok(Done {
            text: format!("Automatic sync is {}", if is_on { "on" } else { "off" }),
            ..Done::default()
        })
    }

    /// Runs `dots`, which mostly says in words and not by its end whether something worked.
    fn tell(&self, what: &str, live: &Live) -> Result<String> {
        let mut command = Command::new(&self.program);
        command.arg(what);
        run::clean(&mut command);
        live.log.command(&command);
        let output = run::output(command, b"")?;
        let said = [output.stdout, output.stderr].concat();
        let said = String::from_utf8_lossy(&said).trim().to_string();
        said.lines().for_each(|line| live.log.line(line));
        Ok(said)
    }

    /// Where a folder stands. A name that leads somewhere else is none.
    fn standing(&self, name: &OsStr) -> Result<Standing> {
        let mut parts = Path::new(name).components();
        let is_name =
            matches!((parts.next(), parts.next()), (Some(Component::Normal(one)), None) if one == name);
        is_name.then(|| folders::standing(self, name)).flatten().ok_or_else(|| {
            let advice = format!("Look into {}.", display(&self.config));
            let problem = Problem::new(format!("There is no folder “{}”", name.display()), advice);
            problem.because("Perhaps it was moved or deleted in the meantime.").after_change().into()
        })
    }
}
