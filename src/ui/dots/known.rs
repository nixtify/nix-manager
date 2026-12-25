//! What the program knows about the dots, and how it finds that out. All of it stays while the window is closed.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Result;
use gtk::glib;

use super::super::{
    App,
    page::{Page, What},
    widgets::background,
};
use crate::{
    engine::{
        check::now,
        dots::{Caution, Change, Dots, Files, Folder, Need, Piece, Standing, State, Winner},
        explain::Problem,
        login::{GitHub, Invitation, Server},
        pull::Commit,
    },
    util::Cancel,
};

/// So many seconds an answer of the server is good enough for somebody who only looks.
const FRESH: i64 = 10 * 60;
/// How long the last folder is still there while the next one is read.
const PATIENCE: Duration = Duration::from_millis(400);
/// Changed files whose lines are read. Nobody looks through more of them.
const SHEETS: usize = 24;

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
    /// What came of the last sync.
    pub said: Option<String>,
    /// What has to be entered on the page of GitHub.
    pub invitation: Option<Invitation>,
    pub is_asking: bool,
    is_reading: bool,
    /// Something is different since the reading began.
    is_old: bool,
    /// When the server was asked for the last time, with or without an answer.
    tried: Option<Instant>,
    /// Stops the search for passwords in a folder that nobody looks at any more.
    inspection: Cancel,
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

/// What somebody has chosen on the page and not used yet.
#[derive(Default)]
pub struct Choice {
    pub query: String,
    pub folder: Option<OsString>,
    /// The earlier version that somebody thinks about.
    pub version: Option<String>,
    /// The version that stays, for files that both sides have changed.
    pub winners: BTreeMap<PathBuf, Winner>,
}

/// Everything about one folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub folder: Folder,
    /// The version that it is compared with. Nothing for what is on its way.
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

impl Known {
    pub fn is_asked_recently(&self) -> bool {
        let is_fresh = |time: i64| now() - time < FRESH;
        let has_tried = |tried: Instant| tried.elapsed() < Duration::from_secs(FRESH as u64);
        let asked = self.state.as_ref().and_then(|state| state.asked);
        asked.is_some_and(is_fresh) || self.tried.is_some_and(has_tried)
    }

    pub fn needs_login(&self) -> bool {
        self.refusal.as_ref().is_some_and(|refusal| refusal.needs_login)
    }
}

impl Choice {
    /// Forgets what does not fit any more, and finds something to look at.
    fn fit(&mut self, state: &State, needs_login: bool) {
        self.winners.retain(|file, _| state.traffic.conflicts.contains(file));
        let is_there = |name: &OsString| state.folders.iter().any(|folder| folder.name == *name);
        if self.folder.as_ref().is_some_and(|name| !is_there(name)) {
            (self.folder, self.version) = (None, None);
        }
        // Then the page says how to sign in. Who wants to see a folder all the same can still choose one.
        if self.folder.is_none() && !needs_login {
            self.folder = first(state);
        }
    }
}

/// The folder that needs somebody the most.
fn first(state: &State) -> Option<OsString> {
    let traffic = &state.traffic;
    let torn = traffic.conflicts.iter().filter_map(|file| file.iter().next()).next();
    let changed = || state.folders.iter().find(|folder| folder.unsent + folder.waiting > 0);
    let linked = || state.folders.iter().find(|folder| folder.standing == Standing::Linked);
    torn.map(Into::into).or_else(|| changed().or_else(linked).map(|folder| folder.name.clone()))
}

impl Look {
    fn read(dots: &Dots, state: &State, folder: Folder, version: Option<String>) -> Self {
        let name = Path::new(&folder.name);
        let (sheets, problem) = match &version {
            Some(version) => match dots.since(version, name) {
                Ok(changes) => (sheets(changes, Way::Back, &[]), None),
                Err(error) => (Vec::new(), Some(Problem::of(&error))),
            },
            None => {
                let own = |list: &[Change]| -> Vec<Change> {
                    list.iter().filter(|change| change.app() == folder.name).cloned().collect()
                };
                let (torn, traffic) = (&state.traffic.conflicts, &state.traffic);
                let mut both = sheets(own(&traffic.unsent), Way::Here, torn);
                both.extend(sheets(own(&traffic.waiting), Way::There, torn));
                // What needs an answer comes first, and both sides of a file stand together.
                both.sort_by(|one, other| {
                    let place = |sheet: &Sheet| (!sheet.is_torn, sheet.change.path.clone());
                    place(one).cmp(&place(other))
                });
                (both, None)
            }
        };
        let versions = match folder.standing {
            Standing::Here | Standing::Coming => Vec::new(),
            _ => dots.versions(name).unwrap_or_default(),
        };
        let files = if sheets.is_empty() { dots.files(&folder) } else { Files::default() };
        let mut look = Self {
            rest: sheets.len().saturating_sub(SHEETS),
            sheets,
            files,
            versions,
            cautions: None,
            problem,
            folder,
            version,
        };
        look.sheets.truncate(SHEETS);
        for sheet in &mut look.sheets {
            match dots.lines(&sheet.change) {
                Ok(pieces) => sheet.pieces = pieces,
                Err(error) => look.problem = Some(Problem::of(&error)),
            }
        }
        look
    }

    /// Whether this can be taken into the repository, so that it matters what is in its files.
    fn is_offered(&self) -> bool {
        self.version.is_none() && matches!(self.folder.standing, Standing::Here | Standing::Double)
    }

    pub fn is_for(&self, choice: &Choice) -> bool {
        choice.folder.as_ref() == Some(&self.folder.name) && self.version == choice.version
    }
}

fn sheets(changes: Vec<Change>, way: Way, torn: &[PathBuf]) -> Vec<Sheet> {
    let sheet = |change: Change| Sheet { is_torn: torn.contains(&change.path), change, way, pieces: None };
    changes.into_iter().map(sheet).collect()
}

/// What the server says about who is signed in. That can take as long as the network needs.
fn login(server: &Server) -> Login {
    let github = GitHub::default();
    if !server.is_for_gh() {
        return Login::default();
    }
    Login { account: github.account(), is_private: github.is_private(server) }
}

impl App {
    /// Looks whether this computer has dots. A new system can have brought them.
    pub(in crate::ui) fn find_dots(&self) {
        let place = Dots::find();
        self.dots.borrow_mut().place = place;
    }

    pub(super) fn dots_changed(self: &Rc<Self>, what: What) {
        self.changed_on(&[Page::Dots], what);
    }

    /// Somebody looks at the page: brings it in line with the files, and asks the server if that was a while ago.
    pub(super) fn visit_dots(self: &Rc<Self>) {
        self.read_dots();
        if !self.dots.borrow().is_asked_recently() {
            self.ask_dots();
        }
    }

    /// Finds out how everything stands, without the server.
    pub(super) fn read_dots(self: &Rc<Self>) {
        let dots = {
            let mut known = self.dots.borrow_mut();
            let Some(dots) = known.place.clone() else { return };
            known.is_old = known.is_reading;
            if known.is_reading {
                return;
            }
            known.is_reading = true;
            dots
        };
        let app = Rc::clone(self);
        background(
            move || {
                let state = dots.state();
                // Only as long as there is a conflict, this is the reason why it is off.
                let gave_up = (!state.traffic.conflicts.is_empty()).then(|| dots.gave_up()).flatten();
                (state, Server::of(&dots.repo), gave_up)
            },
            move |(state, server, gave_up)| {
                let is_old = {
                    let mut known = app.dots.borrow_mut();
                    (known.server, known.gave_up, known.is_reading) = (server, gave_up, false);
                    known.is_old
                };
                app.put_dots(state);
                if is_old {
                    app.read_dots();
                }
            },
        );
    }

    /// Shows a new state, and everything about the chosen folder that comes with it.
    pub(super) fn put_dots(self: &Rc<Self>, state: State) {
        {
            let mut known = self.dots.borrow_mut();
            self.choices.borrow_mut().dots.fit(&state, known.needs_login());
            known.state = Some(Arc::new(state));
        }
        self.dots_changed(What::DATA);
        self.look_into_folder();
    }

    /// Asks the server what is new, and who is signed in.
    pub(super) fn ask_dots(self: &Rc<Self>) {
        let dots = {
            let mut known = self.dots.borrow_mut();
            let Some(dots) = known.place.clone().filter(|_| !known.is_asking) else { return };
            (known.is_asking, known.tried) = (true, Some(Instant::now()));
            dots
        };
        self.dots_changed(What::DATA);
        let app = Rc::clone(self);
        background(
            move || {
                let answer = dots.ask();
                let login = Server::of(&dots.repo).map(|server| login(&server));
                (answer, login.unwrap_or_default())
            },
            move |(answer, login)| {
                {
                    let mut known = app.dots.borrow_mut();
                    (known.is_asking, known.refusal, known.login) = (false, refusal(answer), login);
                }
                app.dots_changed(What::DATA);
                app.read_dots();
            },
        );
    }

    /// Finds out what the pane beside the folders has to show.
    pub(super) fn look_into_folder(self: &Rc<Self>) {
        let (name, version) = {
            let choices = self.choices.borrow();
            let Some(name) = choices.dots.folder.clone() else { return };
            (name, choices.dots.version.clone())
        };
        let known = self.dots.borrow();
        let (Some(dots), Some(state)) = (known.place.clone(), known.state.clone()) else { return };
        let Some(folder) = state.folders.iter().find(|folder| folder.name == name).cloned() else { return };
        drop(known);
        let app = Rc::clone(self);
        background(move || Look::read(&dots, &state, folder, version), move |look| app.put_look(look));
        // What was there before stays for a moment, so that nothing flashes. After that it would be confusing.
        let app = Rc::clone(self);
        glib::timeout_add_local_once(PATIENCE, move || {
            let is_late = {
                let choices = app.choices.borrow();
                let mut known = app.dots.borrow_mut();
                known.look.take_if(|look| !look.is_for(&choices.dots)).is_some()
            };
            if is_late {
                app.dots_changed(What::CHOICE);
            }
        });
    }

    fn put_look(self: &Rc<Self>, mut look: Look) {
        // Somebody was faster and has chosen something else.
        if !look.is_for(&self.choices.borrow().dots) {
            return;
        }
        let wants_inspection = {
            let mut known = self.dots.borrow_mut();
            // As long as nothing in the folder has changed, nobody has to read all of its files again.
            let before = known.look.take().filter(|before| before.folder == look.folder);
            look.cautions = before.and_then(|before| before.cautions);
            let wants_inspection = look.is_offered() && look.cautions.is_none();
            known.look = Some(look);
            wants_inspection
        };
        self.dots_changed(What::CHOICE);
        if wants_inspection {
            self.inspect_folder();
        }
    }

    /// Looks for passwords and other things that nobody wants to share.
    fn inspect_folder(self: &Rc<Self>) {
        let (dots, folder, cancel) = {
            let mut known = self.dots.borrow_mut();
            known.inspection.cancel();
            known.inspection = Cancel::default();
            let (Some(dots), Some(look)) = (known.place.clone(), &known.look) else { return };
            (dots, look.folder.clone(), known.inspection.clone())
        };
        let (app, stop) = (Rc::clone(self), cancel.clone());
        let name = folder.name.clone();
        background(
            move || dots.inspect(&name, &cancel),
            move |cautions| {
                if stop.is_cancelled() {
                    return;
                }
                if let Some(look) = &mut app.dots.borrow_mut().look
                    && look.folder == folder
                {
                    look.cautions = Some(cautions);
                }
                app.dots_changed(What::CHOICE);
            },
        );
    }

    /// Shows another folder, or the same one compared with an earlier version.
    pub(super) fn choose_dots(self: &Rc<Self>, folder: Option<OsString>, version: Option<String>) {
        {
            let choice = &mut self.choices.borrow_mut().dots;
            if (&choice.folder, &choice.version) == (&folder, &version) {
                return;
            }
            (choice.folder, choice.version) = (folder, version);
        }
        self.dots_changed(What::CHOICE);
        self.look_into_folder();
    }
}

fn refusal(answer: Result<()>) -> Option<Refusal> {
    let error = answer.err()?;
    Some(Refusal { problem: Problem::of(&error), needs_login: Need::of(&error) == Some(Need::Login) })
}
