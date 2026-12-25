//! What a job has changed, by looking and not by guessing. Two pictures are compared, one from before the job and one
//! from after it. That is right also if the program or the computer stopped in the middle.

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::{generations, live::State, profiles, store};

/// The most important thing that is different now. Later ones count more.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Changed {
    #[default]
    Nothing,
    /// Only what nobody needs is gone from the store.
    Store,
    /// Files of the dots, or their repository.
    Dots,
    /// The programs of the user.
    Programs,
    /// Files of the configuration.
    Configuration,
    /// The list of generations, or the one that the computer starts with.
    Profile,
    /// What runs.
    System,
    /// Something began, and nobody knows how it ended.
    Unknown,
}

impl Changed {
    /// The last line of every failure and of every stop.
    pub fn sentence(self) -> &'static str {
        match self {
            Self::Nothing => "Nothing was changed.",
            Self::Store => "What is gone was not needed any more. Your system is as it was before.",
            Self::Dots => {
                "Something in the folder of the dots has changed already. The system is as it was before."
            }
            Self::Programs => "Your programs have changed. The system is as it was before.",
            Self::Configuration => {
                "Files of the configuration have changed. The system that runs is as it was before."
            }
            Self::Profile => "The list of generations has changed. The system that runs is as it was before.",
            Self::System => "The new system runs already.",
            Self::Unknown => "It is not certain what was changed. The page Generations shows what runs now.",
        }
    }
}

/// Everything that a job can change, as it is at one moment. Reading that takes no time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    running: Option<String>,
    /// The generation that comes with the next start.
    next: Option<PathBuf>,
    generations: Vec<u32>,
    programs: Option<String>,
}

impl Snapshot {
    pub fn now() -> Self {
        Self::of(Path::new(generations::RUNNING), Path::new(generations::PROFILES), &profiles::link())
    }

    fn of(running: &Path, profiles: &Path, programs: &Path) -> Self {
        let numbers = generations::links(profiles, "system");
        Self {
            running: store::target(running),
            next: fs::read_link(profiles.join("system")).ok(),
            generations: numbers.into_iter().map(|(number, ..)| number).collect(),
            programs: store::target(programs),
        }
    }

    /// What is different in a later picture. Something that the job cannot have done was somebody else.
    fn changed(&self, now: &Self, reach: Changed) -> Changed {
        let list = [
            (Changed::System, self.running != now.running),
            (Changed::Profile, self.next != now.next || self.generations != now.generations),
            (Changed::Programs, self.programs != now.programs),
        ];
        let seen = list.into_iter().find(|(what, is_different)| *is_different && *what <= reach);
        seen.map_or(Changed::Nothing, |(what, _)| what)
    }

    /// What a job has changed since then. `state` is what it says itself, and `reach` the most that it could do.
    pub fn since(&self, state: &State, reach: Changed) -> Changed {
        self.compare(&Self::now(), state, reach)
    }

    fn compare(&self, now: &Self, state: &State, reach: Changed) -> Changed {
        let seen = self.changed(now, reach).max(state.changed);
        // Until the end is known, it can be in the middle of anything, except if the new system is in place.
        if state.is_open && seen != Changed::System { Changed::Unknown } else { seen }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::util::Scratch;

    /// A computer with one generation, and ways to change it.
    struct Computer(Scratch);

    impl Computer {
        fn new(name: &str) -> Self {
            let computer = Self(Scratch::new(name));
            for (link, target) in
                [("running", "one"), ("system-1-link", "one"), ("system", "system-1-link"), ("programs", "a")]
            {
                computer.link(link, target);
            }
            computer
        }

        fn link(&self, name: &str, target: &str) {
            let path = self.0.0.join(name);
            let _ = fs::remove_file(&path);
            symlink(target, path).unwrap();
        }

        fn look(&self) -> Snapshot {
            let folder = &self.0.0;
            // The names of the store are not real here, so the links themselves have to do.
            let read = |name: &str| fs::read_link(folder.join(name)).unwrap().display().to_string();
            Snapshot {
                running: Some(read("running")),
                programs: Some(read("programs")),
                ..Snapshot::of(&folder.join("running"), folder, &folder.join("programs"))
            }
        }
    }

    #[test]
    fn the_most_important_change_counts() {
        let computer = Computer::new("changed");
        let before = computer.look();
        let state = State::default();
        let changed = |reach| before.compare(&computer.look(), &state, reach);
        assert_eq!(changed(Changed::System), Changed::Nothing);
        computer.link("programs", "b");
        assert_eq!(changed(Changed::System), Changed::Programs);
        computer.link("system-2-link", "two");
        assert_eq!(changed(Changed::System), Changed::Profile);
        computer.link("system", "system-2-link");
        assert_eq!(changed(Changed::System), Changed::Profile);
        // Somebody has switched in a terminal while this one was only building.
        computer.link("running", "two");
        assert_eq!(changed(Changed::System), Changed::System);
        assert_eq!(changed(Changed::Configuration), Changed::Programs);
        assert_eq!(changed(Changed::Nothing), Changed::Nothing);
    }

    #[test]
    fn what_has_no_end_is_not_certain() {
        let computer = Computer::new("changed-open");
        let before = computer.look();
        let mut state = State::default();
        state.is_open = true;
        computer.link("system", "system-2-link");
        assert_eq!(before.compare(&computer.look(), &state, Changed::System), Changed::Unknown);
        computer.link("running", "two");
        assert_eq!(before.compare(&computer.look(), &state, Changed::System), Changed::System);
        (state.is_open, state.changed) = (false, Changed::Configuration);
        assert_eq!(before.compare(&before, &state, Changed::Nothing), Changed::Configuration);
    }

    #[test]
    fn nothing_is_only_said_if_it_is_true() {
        use Changed::*;
        for changed in [Store, Dots, Programs, Configuration, Profile, System, Unknown] {
            assert!(!changed.sentence().contains("Nothing"), "{changed:?}");
        }
    }
}
