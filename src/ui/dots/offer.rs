//! How the chosen folder stands in plain words, and what can be done with it.

use std::{ffi::OsString, path::Path};

use super::{
    super::words,
    footer::source,
    look::{Look, Way},
    who,
};
use crate::{
    engine::dots::{Caution, Folder, Standing},
    paths::display,
};

/// Reasons that are named. The others are the same in other words.
const REASONS: usize = 4;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offer {
    pub title: String,
    pub text: String,
    /// What to know before, and whether that is a danger.
    pub warnings: Vec<(String, bool)>,
    /// The best one comes last.
    pub deeds: Vec<Deed>,
    /// Why nothing can be done right now.
    pub hurdle: Option<&'static str>,
}

/// Something to do with one folder.
#[derive(Clone, Debug, PartialEq)]
pub enum Deed {
    /// If the repository has one already, it is replaced.
    TakeIn {
        name: OsString,
        cautions: Vec<Caution>,
        replaces: bool,
    },
    Use {
        name: OsString,
    },
    LeaveOut {
        name: OsString,
    },
    TakeBack {
        name: OsString,
        commit: String,
    },
    /// Closes the earlier version.
    Stay {
        name: OsString,
    },
}

impl Deed {
    pub fn text(&self) -> &'static str {
        match self {
            Self::TakeIn { cautions, .. } if cautions.iter().any(Caution::is_secret) => {
                "Take in all the same"
            }
            Self::TakeIn { replaces: true, .. } => "Take in this one",
            Self::TakeIn { .. } => "Take in",
            Self::Use { .. } => "Use it here",
            Self::LeaveOut { .. } => "Leave out",
            Self::TakeBack { .. } => "Take back",
            Self::Stay { .. } => "Close",
        }
    }

    pub fn hint(&self) -> &'static str {
        match self {
            Self::TakeIn { .. } => "Moves the folder into the repository and links it back",
            Self::Use { .. } => "Links this folder to the one in the repository",
            Self::LeaveOut { .. } => "Gives this computer a folder of its own",
            Self::TakeBack { .. } => "Makes the folder look as it did then",
            Self::Stay { .. } => "Leaves everything as it is (Esc)",
        }
    }
}

/// `own` is the name of this computer, and `copies` the place for what is replaced.
pub fn offer(look: &Look, own: &str, copies: &Path, is_working: bool) -> Offer {
    let mut offer = match &look.version {
        Some(version) => way_back(look, version, own),
        None if look.sheets.iter().any(|sheet| sheet.is_torn) => Offer {
            title: "Changed on both sides".into(),
            text: format!("Choose what stays. Both versions are kept in {}", display(copies)),
            ..Offer::default()
        },
        None => standing(look),
    };
    let waits = look.is_offered() && look.cautions.is_none();
    offer.warnings.extend(look.problem.iter().map(|problem| (problem.title.clone(), true)));
    offer.hurdle = match (is_working, waits, &look.problem) {
        (true, ..) => Some("Something else is running"),
        (_, true, Some(_)) => Some("Nobody knows what is in its files"),
        (_, true, None) => Some("Its files are still being looked at"),
        _ => None,
    };
    offer
}

/// What "Take back" would do with this version.
fn way_back(look: &Look, version: &str, own: &str) -> Offer {
    let name = look.folder.name.clone();
    let commit = look.versions.iter().find(|commit| commit.id == version);
    let count = look.sheets.len() + look.rest;
    let mut deeds = vec![Deed::Stay { name: name.clone() }];
    if count > 0 {
        deeds.push(Deed::TakeBack { name, commit: version.into() });
    }
    Offer {
        title: commit.map_or("An earlier version".into(), |commit| {
            format!("{}, {}", words::moment(commit.time), who(commit, own))
        }),
        text: match count {
            0 => "It looks like that already".into(),
            count => {
                format!("Taking this back changes {}. What is there now is kept", words::count(count, "file"))
            }
        },
        deeds,
        ..Offer::default()
    }
}

fn standing(look: &Look) -> Offer {
    let folder = &look.folder;
    let name = folder.name.clone();
    let cautions = look.cautions.clone().unwrap_or_default();
    let take_in = |replaces| Deed::TakeIn { name: folder.name.clone(), cautions: cautions.clone(), replaces };
    let (title, text, deeds) = match &folder.standing {
        Standing::Linked if folder.is_ignored => {
            let text = "Git ignores everything in this folder, so your other computers do not get it";
            ("Only on this computer", text.into(), vec![Deed::LeaveOut { name }])
        }
        Standing::Linked => {
            let text = if folder.is_managed {
                "Every computer with your configuration has it"
            } else {
                "Add it to the list of dots in your configuration, so that the others use it as well"
            };
            ("In your repository", text.into(), vec![Deed::LeaveOut { name }])
        }
        Standing::Here => {
            let text = match &look.cautions {
                None => "Looking for passwords and other things that nobody should share",
                Some(cautions) if cautions.iter().any(Caution::is_secret) => "Better leave it out",
                Some(_) => "Take it in, and your other computers can use it as well",
            };
            // Git would send none of its files.
            let is_possible = !cautions.contains(&Caution::OwnRepository("".into()));
            let deeds = if is_possible { vec![take_in(false)] } else { Vec::new() };
            ("Only on this computer", text.into(), deeds)
        }
        Standing::Unused => {
            let text = "This computer has no folder with this name";
            ("In your repository, but not used here", text.into(), vec![Deed::Use { name }])
        }
        Standing::Double => {
            let text = "Here you see the one of this computer. It is kept if you use the other one";
            let deeds = vec![take_in(true), Deed::Use { name }];
            ("In your repository, but this computer has its own", text.into(), deeds)
        }
        Standing::Coming => {
            let sheets = look.sheets.iter().filter(|sheet| sheet.way == Way::There);
            let changes: Vec<_> = sheets.map(|sheet| sheet.change.clone()).collect();
            let text = format!("It is new {}, and comes with the next sync", source(&changes));
            ("Not here yet", text, Vec::new())
        }
        Standing::Gone => {
            let text = "Somebody has deleted it. Choose an earlier version to get it back";
            ("Not in your repository any more", text.into(), Vec::new())
        }
        Standing::Elsewhere { to, is_broken, is_in_repository } => {
            let title = if *is_broken { "A link to nowhere" } else { "A link to another place" };
            let is_free = *is_broken && *is_in_repository;
            let deeds = if is_free { vec![Deed::Use { name }] } else { Vec::new() };
            (title, format!("It leads to {}", display(to)), deeds)
        }
    };
    let warnings = cautions.iter().take(REASONS).map(|caution| (caution.text(), caution.is_secret()));
    let shown = look.files.list.len();
    let cut = (shown > 0 && !look.files.is_all).then(|| format!("The first {shown} are shown"));
    Offer {
        title: title.into(),
        text: [size(folder), cut, Some(text)].into_iter().flatten().collect::<Vec<_>>().join(". "),
        warnings: warnings.collect(),
        deeds,
        ..Offer::default()
    }
}

/// "3 files, 12 KB", if somebody has counted.
fn size(folder: &Folder) -> Option<String> {
    let size = &folder.size;
    let more = if size.is_all { "" } else { "more than " };
    (size.files > 0)
        .then(|| format!("{more}{}, {}", words::count(size.files, "file"), words::size(size.bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{
        dots::{File, Files, Size},
        explain::Problem,
    };

    fn look(standing: Standing, cautions: Option<Vec<Caution>>) -> Look {
        Look { cautions, ..Look::new(Folder::plain("app", standing), None) }
    }

    fn offered(look: &Look) -> Offer {
        offer(look, "desk", Path::new("/copies"), false)
    }

    fn deeds(look: &Look) -> Vec<&'static str> {
        offered(look).deeds.iter().map(Deed::text).collect()
    }

    #[test]
    fn nothing_is_taken_in_before_its_files_were_read() {
        let mut look = look(Standing::Here, None);
        assert_eq!(offered(&look).hurdle, Some("Its files are still being looked at"));
        look.problem = Some(Problem::new("Broken", ""));
        assert_eq!(offered(&look).hurdle, Some("Nobody knows what is in its files"));
        (look.cautions, look.problem) = (Some(Vec::new()), None);
        assert_eq!((offered(&look).hurdle, deeds(&look)), (None, vec!["Take in"]));
        assert!(offer(&look, "desk", Path::new("/copies"), true).hurdle.is_some());
    }

    #[test]
    fn a_folder_with_a_password_says_so() {
        let secret = Caution::Secret("hosts.yml".into(), 1);
        let look = look(Standing::Here, Some(vec![secret, Caution::Cache("cache".into())]));
        let offer = offered(&look);
        assert_eq!(offer.deeds[0].text(), "Take in all the same");
        assert_eq!(offer.warnings.iter().map(|(_, is_bad)| *is_bad).collect::<Vec<_>>(), [true, false]);
        assert!(offer.text.contains("Better leave it out"));
    }

    #[test]
    fn only_what_works_is_offered() {
        let elsewhere = |is_broken, is_in_repository| {
            look(Standing::Elsewhere { to: "/x".into(), is_broken, is_in_repository }, None)
        };
        let own = look(Standing::Here, Some(vec![Caution::OwnRepository("".into())]));
        for (look, wanted) in [
            (look(Standing::Linked, None), vec!["Leave out"]),
            (look(Standing::Unused, None), vec!["Use it here"]),
            (look(Standing::Double, Some(Vec::new())), vec!["Take in this one", "Use it here"]),
            (look(Standing::Coming, None), vec![]),
            (look(Standing::Gone, None), vec![]),
            (elsewhere(true, true), vec!["Use it here"]),
            (elsewhere(false, true), vec![]),
            (elsewhere(true, false), vec![]),
            (own, vec![]),
        ] {
            assert_eq!(deeds(&look), wanted, "{look:?}");
        }
    }

    #[test]
    fn an_earlier_version_that_changes_nothing_cannot_be_taken_back() {
        let mut look = look(Standing::Linked, None);
        look.version = Some("abc".into());
        assert_eq!(deeds(&look), ["Close"]);
        look.rest = 2;
        let offer = offered(&look);
        assert_eq!(offer.deeds[1], Deed::TakeBack { name: "app".into(), commit: "abc".into() });
        assert!(offer.text.starts_with("Taking this back changes 2 files"));
    }
    #[test]
    fn a_folder_that_only_this_computer_uses_says_so() {
        let mut look = look(Standing::Linked, None);
        assert!(offered(&look).text.starts_with("Add it to the list"));
        look.folder.is_managed = true;
        assert!(offered(&look).text.starts_with("Every computer"));
        // The list alone sends nothing.
        look.folder.is_ignored = true;
        assert!(offered(&look).text.starts_with("Git ignores everything"));
    }

    #[test]
    fn a_list_that_is_cut_says_so() {
        let mut look = look(Standing::Unused, None);
        assert!(!offered(&look).text.contains("shown"));
        look.folder.size = Size { files: 900, bytes: 2_000_000, is_all: false };
        let file = File { path: "x".into(), bytes: 1, time: 0, by: None, is_ignored: false };
        look.files = Files { list: vec![file; 500], is_all: false };
        assert!(offered(&look).text.starts_with("more than 900 files, 2.0 MB. The first 500 are shown"));
    }
}
