//! Everything that there is to know about one folder, read at once.

use std::path::{Path, PathBuf};

use anyhow::Result;

use super::known::Choice;
#[cfg(test)]
use crate::engine::dots::Source;
use crate::engine::{
    dots::{Caution, Change, Dots, Files, Folder, Piece, Standing, State},
    explain::Problem,
    pull::Commit,
};

/// Changed files whose lines are read. Nobody looks through more of them.
const SHEETS: usize = 24;

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub folder: Folder,
    /// The earlier version that it is compared with. Nothing for what is on its way.
    pub version: Option<String>,
    pub sheets: Vec<Sheet>,
    /// Changed files that are not among the sheets.
    pub rest: usize,
    /// What is in it, where nothing is different.
    pub files: Files,
    pub versions: Vec<Commit>,
    /// What speaks against sharing it. Nothing as long as nobody has looked into its files.
    pub cautions: Option<Vec<Caution>>,
    /// Why there is less here than there should be.
    pub problem: Option<Problem>,
}

/// One changed file.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub change: Change,
    pub way: Way,
    /// Nothing for a file that is not made of lines.
    pub pieces: Option<Vec<Piece>>,
    /// Whether the other side has changed it as well, and somebody has to choose.
    pub is_torn: bool,
}

/// Where a change comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// It was made on this computer.
    Here,
    /// Another computer has sent it.
    There,
    /// It would come back with an earlier version.
    Back,
}

impl Look {
    pub fn new(folder: Folder, version: Option<String>) -> Self {
        Self {
            folder,
            version,
            sheets: Vec::new(),
            rest: 0,
            files: Files::default(),
            versions: Vec::new(),
            cautions: None,
            problem: None,
        }
    }

    pub fn failed(folder: Folder, version: Option<String>, problem: Problem) -> Self {
        Self { problem: Some(problem), ..Self::new(folder, version) }
    }

    pub fn read(dots: &Dots, state: &State, folder: Folder, version: Option<String>) -> Result<Self> {
        let mut look = Self::new(folder, version);
        let name = Path::new(&look.folder.name);
        if !matches!(look.folder.standing, Standing::Here | Standing::Coming) {
            look.versions = dots.versions(name)?;
        }
        look.sheets = match &look.version {
            Some(version) => sheets(dots.since(version, name)?, Way::Back, &[]),
            None => on_the_way(state, &look.folder),
        };
        if look.sheets.is_empty() && look.version.is_none() {
            look.files = dots.files(&look.folder);
        }
        look.rest = look.sheets.len().saturating_sub(SHEETS);
        look.sheets.truncate(SHEETS);
        for sheet in &mut look.sheets {
            sheet.pieces = dots.lines(&sheet.change)?;
        }
        Ok(look)
    }

    /// Whether this can be taken into the repository, so that it matters what is in its files.
    pub fn is_offered(&self) -> bool {
        self.version.is_none() && matches!(self.folder.standing, Standing::Here | Standing::Double)
    }

    pub fn is_for(&self, choice: &Choice) -> bool {
        choice.folder.as_ref() == Some(&self.folder.name) && self.version == choice.version
    }
}

/// What goes and what comes. A file that needs an answer stands first, and both sides of it stand together.
fn on_the_way(state: &State, folder: &Folder) -> Vec<Sheet> {
    let own = |list: &[Change]| -> Vec<Change> {
        list.iter().filter(|change| change.app() == folder.name).cloned().collect()
    };
    let traffic = &state.traffic;
    let mut both = sheets(own(&traffic.unsent), Way::Here, &traffic.conflicts);
    both.extend(sheets(own(&traffic.waiting), Way::There, &traffic.conflicts));
    both.sort_by(|one, other| {
        let place = |sheet: &Sheet| (!sheet.is_torn, sheet.change.path.clone());
        place(one).cmp(&place(other))
    });
    both
}

fn sheets(changes: Vec<Change>, way: Way, torn: &[PathBuf]) -> Vec<Sheet> {
    let sheet = |change: Change| {
        // One side can have a folder where the other one has a file.
        let is_torn = torn.iter().any(|file| change.path.starts_with(file));
        Sheet { change, way, pieces: None, is_torn }
    };
    changes.into_iter().map(sheet).collect()
}

/// For tests: a changed file, and the computer whose commit has done that.
#[cfg(test)]
pub fn sample(path: &str, by: Option<&str>) -> Change {
    let by = by.map(|name| Commit { title: format!("dots: {name} 2026-01-01"), ..Commit::default() });
    Change {
        path: path.into(),
        before: Some(Source::File),
        after: Some(Source::File),
        lines: Some((1, 1)),
        sizes: (10, 12),
        by,
        time: None,
        is_too_large: false,
        is_kept: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_needs_an_answer_comes_first() {
        let mut state = State::default();
        state.traffic.unsent = vec![sample("app/a", None), sample("app/z", None), sample("other/x", None)];
        state.traffic.waiting = vec![sample("app/b", Some("laptop")), sample("app/z", Some("laptop"))];
        state.traffic.conflicts = vec!["app/z".into()];
        let sheets = on_the_way(&state, &Folder::plain("app", Standing::Linked));
        let shown = |sheet: &Sheet| (sheet.change.path.display().to_string(), sheet.way, sheet.is_torn);
        assert_eq!(
            sheets.iter().map(shown).collect::<Vec<_>>(),
            [
                ("app/z".into(), Way::Here, true),
                ("app/z".into(), Way::There, true),
                ("app/a".into(), Way::Here, false),
                ("app/b".into(), Way::There, false),
            ]
        );
    }

    #[test]
    fn a_folder_in_place_of_a_file_needs_an_answer_too() {
        let changes = vec![sample("app/conf/one", None), sample("app/config", None)];
        let torn: Vec<bool> =
            sheets(changes, Way::Here, &["app/conf".into()]).iter().map(|sheet| sheet.is_torn).collect();
        assert_eq!(torn, [true, false]);
    }
}
