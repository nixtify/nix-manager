//! How the chosen folder stands in plain words, and what can be done with it.

use std::ffi::OsString;

use super::{
    super::words,
    footer::source,
    known::{Known, Look, Way},
};
use crate::{
    engine::dots::{Caution, Standing},
    paths::display,
};

/// Reasons that are named. The others are the same in other words.
const REASONS: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub title: String,
    pub text: String,
    /// What to know before, and whether that is a danger.
    pub warnings: Vec<(String, bool)>,
    /// The best one comes last.
    pub deeds: Vec<Deed>,
    pub is_ready: bool,
    /// Why nothing can be done right now.
    pub hurdle: Option<&'static str>,
}

/// Something to do with one folder.
#[derive(Clone, Debug, PartialEq)]
pub enum Deed {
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
            Self::TakeIn { replaces: true, .. } => "Take in this one instead",
            Self::TakeIn { cautions, .. } if cautions.iter().any(Caution::is_secret) => {
                "Take in all the same"
            }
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

    /// Whether it should not ask for attention.
    pub fn is_quiet(&self) -> bool {
        match self {
            Self::LeaveOut { .. } | Self::Stay { .. } => true,
            Self::TakeIn { cautions, replaces, .. } => *replaces || cautions.iter().any(Caution::is_secret),
            Self::Use { .. } | Self::TakeBack { .. } => false,
        }
    }
}

pub fn offer(look: &Look, known: &Known, is_working: bool) -> Offer {
    let name = look.folder.name.clone();
    let is_checked = look.cautions.is_some();
    let cautions = look.cautions.clone().unwrap_or_default();
    let mut warnings = Vec::new();
    if let Some(version) = &look.version {
        let commit = look.versions.iter().find(|commit| commit.id == *version);
        let count = look.sheets.len() + look.rest;
        return Offer {
            title: format!("As it was {}", commit.map_or(String::new(), |commit| words::moment(commit.time))),
            text: match count {
                0 => "It looks like that already".into(),
                count => format!("{} would change. What is here now is kept", words::count(count, "file")),
            },
            deeds: if count == 0 {
                vec![Deed::Stay { name }]
            } else {
                vec![Deed::Stay { name: name.clone() }, Deed::TakeBack { name, commit: version.clone() }]
            },
            warnings,
            is_ready: !is_working,
            hurdle: is_working.then_some("Something else is running"),
        };
    }
    let (title, text, deeds) = match &look.folder.standing {
        Standing::Linked => {
            let text = if look.folder.is_managed {
                "Every computer with your configuration has it"
            } else {
                "Add it to the list of dots in your configuration, so that the others use it as well"
            };
            ("In your repository".into(), text.into(), vec![Deed::LeaveOut { name }])
        }
        Standing::Here => {
            let text = match &look.cautions {
                None => "Looking for passwords and other things that nobody should share".into(),
                Some(cautions) if cautions.iter().any(Caution::is_secret) => "Better leave it here".into(),
                Some(_) => "Take it in, and your other computers can have it too. A copy stays here".into(),
            };
            let is_repository = cautions.contains(&Caution::OwnRepository("".into()));
            let take_in = Deed::TakeIn { name, cautions: cautions.clone(), replaces: false };
            let deeds = if is_repository { Vec::new() } else { vec![take_in] };
            ("Only on this computer".into(), text, deeds)
        }
        Standing::Unused => {
            let text = "This computer has no folder with this name".to_string();
            ("In your repository, but not used here".into(), text, vec![Deed::Use { name }])
        }
        Standing::Double => {
            let text =
                "This is the one of this computer. Use the other one, and this one is kept as a copy".into();
            let take_in = Deed::TakeIn { name: name.clone(), cautions: cautions.clone(), replaces: true };
            (
                "In your repository, but this computer has its own".into(),
                text,
                vec![take_in, Deed::Use { name }],
            )
        }
        Standing::Coming => {
            let waiting = look.sheets.iter().filter(|sheet| sheet.way == Way::There);
            let waiting: Vec<_> = waiting.map(|sheet| sheet.change.clone()).collect();
            (format!("New {}", source(&waiting)), "It comes with the next sync".into(), Vec::new())
        }
        Standing::Gone => {
            let text = "Somebody has deleted it. Choose an earlier version to get it back".to_string();
            ("Not in your repository any more".into(), text, vec![Deed::LeaveOut { name }])
        }
        Standing::Elsewhere { to, is_broken, is_in_repository } => {
            let title = if *is_broken { "A link to nowhere" } else { "A link to another place" };
            let deeds = if *is_broken && *is_in_repository { vec![Deed::Use { name }] } else { Vec::new() };
            (title.into(), format!("It leads to {}", display(to)), deeds)
        }
    };
    let needs_check = deeds.iter().any(|deed| matches!(deed, Deed::TakeIn { .. })) && !is_checked;
    warnings.extend(cautions.iter().take(REASONS).map(|caution| (caution.text(), caution.is_secret())));
    warnings.extend(look.problem.iter().map(|problem| (problem.title.clone(), true)));
    let _ = known;
    Offer {
        title,
        text,
        warnings,
        deeds,
        is_ready: !is_working && !needs_check,
        hurdle: match (is_working, needs_check) {
            (true, _) => Some("Something else is running"),
            (_, true) => Some("Its files are still being looked at"),
            _ => None,
        },
    }
}
