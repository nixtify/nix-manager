//! What the program knows about the dots, and what somebody has chosen on the page. Both stay while the window is closed.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use super::look::Look;
use crate::{
    engine::{
        check::now,
        dots::{Dots, Folder, Need, Standing, State, Winner},
        explain::Problem,
        login::{Invitation, Server},
    },
    util::Cancel,
};

/// So many seconds an answer of the server is good enough for somebody who only looks.
const FRESH: u32 = 10 * 60;

#[derive(Default)]
pub struct Known {
    /// Nothing on a computer without dots.
    pub place: Option<Dots>,
    /// Nothing before somebody has looked for the first time.
    pub state: Option<Arc<State>>,
    pub look: Option<Look>,
    pub server: Option<Server>,
    pub login: Login,
    /// Why the server has not answered the last time.
    pub refusal: Option<Refusal>,
    /// When `dots` has switched the automatic sync off, because of a conflict.
    pub gave_up: Option<i64>,
    /// What came of the last sync, and when that was.
    pub said: Option<(String, i64)>,
    /// What has to be entered on the page of GitHub.
    pub invitation: Option<Invitation>,
    pub is_asking: bool,
    pub is_reading: bool,
    /// Something is different since the reading began.
    pub is_old: bool,
    /// When the server was asked for the last time, with or without an answer.
    pub tried: Option<Instant>,
    /// Stops the search for passwords in a folder that nobody looks at any more.
    pub inspection: Cancel,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Login {
    pub account: Option<String>,
    pub is_private: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub problem: Problem,
    /// Whether signing in helps.
    pub needs_login: bool,
}

#[derive(Debug, Default)]
pub struct Choice {
    pub query: String,
    pub folder: Option<OsString>,
    /// Whether the page has chosen the folder because nobody else has.
    pub is_first: bool,
    /// The earlier version that somebody thinks about.
    pub version: Option<String>,
    /// The version that stays, for files that both sides have changed.
    pub winners: BTreeMap<PathBuf, Winner>,
    /// What the server had when they were chosen.
    pub seen: Option<String>,
}

impl Known {
    pub fn is_asked_recently(&self) -> bool {
        let asked = self.state.as_ref().and_then(|state| state.asked);
        asked.is_some_and(|time| now() - time < i64::from(FRESH))
            || self.tried.is_some_and(|tried| tried.elapsed() < Duration::from_secs(FRESH.into()))
    }

    pub fn needs_login(&self) -> bool {
        self.refusal.as_ref().is_some_and(|refusal| refusal.needs_login)
    }
}

impl Refusal {
    pub fn new(error: &anyhow::Error) -> Self {
        Self { problem: Problem::of(error), needs_login: Need::of(error) == Some(Need::Login) }
    }
}

impl Choice {
    /// Forgets what is not there any more, and finds something to look at.
    pub fn fit(&mut self, state: &State, needs_login: bool) {
        if self.seen != state.traffic.there {
            // An answer is about two versions that somebody has seen, and one of them can be new now.
            self.winners.clear();
            self.seen.clone_from(&state.traffic.there);
        }
        self.winners.retain(|file, _| state.traffic.conflicts.contains(file));
        let is_there = |name: &OsString| state.folders.iter().any(|folder| folder.name == *name);
        // Without a login the page says how to get one, except to somebody who wants to see a folder all the same.
        if self.folder.as_ref().is_some_and(|name| !is_there(name) || self.is_first && needs_login) {
            (self.folder, self.version) = (None, None);
        }
        if self.folder.is_none() && !needs_login {
            (self.folder, self.is_first) = (first(state), true);
        }
    }
}

/// The folder that needs somebody the most.
fn first(state: &State) -> Option<OsString> {
    let name = |folder: &Folder| folder.name.clone();
    let torn = state.traffic.conflicts.iter().find_map(|file| file.iter().next()).map(OsString::from);
    let find = |fits: fn(&&Folder) -> bool| state.folders.iter().find(fits).map(name);
    torn.or_else(|| find(|folder| folder.unsent + folder.waiting > 0))
        .or_else(|| find(|folder| folder.standing == Standing::Linked))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str, unsent: usize) -> Folder {
        Folder { unsent, ..Folder::plain(name, Standing::Linked) }
    }

    #[test]
    fn the_most_important_folder_comes_first() {
        let mut state =
            State { folders: vec![folder("a", 0), folder("b", 1), folder("c", 0)], ..State::default() };
        assert_eq!(first(&state), Some("b".into()));
        state.traffic.conflicts = vec!["c/x".into()];
        assert_eq!(first(&state), Some("c".into()));
        state =
            State { folders: vec![Folder::plain("own", Standing::Here), folder("d", 0)], ..State::default() };
        assert_eq!(first(&state), Some("d".into()));
    }

    #[test]
    fn a_choice_stays_as_long_as_it_can() {
        let mut state = State { folders: vec![folder("a", 1), folder("b", 0)], ..State::default() };
        let mut choice = Choice::default();
        choice.fit(&state, false);
        assert_eq!((choice.folder.clone(), choice.is_first), (Some("a".into()), true));
        // After a sync another folder would come first, but nothing jumps.
        (state.folders[0].unsent, state.folders[1].unsent) = (0, 1);
        choice.fit(&state, false);
        assert_eq!(choice.folder, Some("a".into()));
        // Signing in is more important than what nobody has asked for.
        choice.fit(&state, true);
        assert_eq!(choice.folder, None);
        (choice.folder, choice.is_first) = (Some("b".into()), false);
        choice.winners.insert("b/x".into(), Winner::Mine);
        choice.fit(&state, true);
        assert_eq!((choice.folder.clone(), choice.winners.len()), (Some("b".into()), 0));
        state.folders.pop();
        choice.fit(&state, false);
        assert_eq!(choice.folder, Some("a".into()));
    }
}
