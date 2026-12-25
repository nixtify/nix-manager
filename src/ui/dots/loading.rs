//! Finds out how the dots stand. Everything is shown as soon as it is known: first what this computer knows, then what the
//! server says.

use std::{
    ffi::OsString,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gtk::glib;

use super::{
    super::{
        App,
        page::{Page, What},
        widgets::background,
    },
    known::{Login, Refusal},
    look::Look,
};
use crate::{
    engine::{
        dots::{Dots, State},
        explain::Problem,
        login::{GitHub, Server},
    },
    util::Cancel,
};

/// How long the last folder is still there while the next one is read.
const PATIENCE: Duration = Duration::from_millis(400);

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
            // What is read right now can be from before the last change.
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
                Ok((state, Server::of(&dots.repo), gave_up))
            },
            move |result| {
                let is_old = {
                    let mut known = app.dots.borrow_mut();
                    known.is_reading = false;
                    std::mem::take(&mut known.is_old)
                };
                if is_old {
                    return app.read_dots();
                }
                let state = match result {
                    Ok((state, server, gave_up)) => {
                        let mut known = app.dots.borrow_mut();
                        (known.server, known.gave_up) = (server, gave_up);
                        state
                    }
                    Err(error) => State { problem: Some(Problem::of(&error)), ..State::default() },
                };
                app.put_dots(state);
            },
        );
    }

    /// Shows how everything stands now, and with it the chosen folder.
    pub(super) fn put_dots(self: &Rc<Self>, state: State) {
        {
            let mut known = self.dots.borrow_mut();
            let choice = &mut self.choices.borrow_mut().dots;
            choice.fit(&state, known.needs_login());
            if choice.folder.is_none() {
                known.look = None;
            }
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
                dots.ask()?;
                Ok(Server::of(&dots.repo).map(|server| login(&server)).unwrap_or_default())
            },
            move |answer| {
                {
                    let mut known = app.dots.borrow_mut();
                    known.is_asking = false;
                    known.refusal = answer.as_ref().err().map(Refusal::new);
                    if let Ok(login) = answer {
                        known.login = login;
                    }
                }
                app.dots_changed(What::DATA);
                app.read_dots();
            },
        );
    }

    /// Finds out what the pane beside the folders has to show.
    fn look_into_folder(self: &Rc<Self>) {
        let (name, version) = {
            let choice = &self.choices.borrow().dots;
            let Some(name) = choice.folder.clone() else { return };
            (name, choice.version.clone())
        };
        let (dots, state) = {
            let known = self.dots.borrow();
            let (Some(dots), Some(state)) = (known.place.clone(), known.state.clone()) else { return };
            (dots, state)
        };
        let Some(folder) = state.folders.iter().find(|folder| folder.name == name).cloned() else { return };
        let (app, about) = (Rc::clone(self), (folder.clone(), version.clone()));
        background(
            move || Look::read(&dots, &state, folder, version),
            move |look| {
                let (folder, version) = about;
                app.put_look(look.unwrap_or_else(|error| Look::failed(folder, version, Problem::of(&error))));
            },
        );
        // What was there before stays for a moment, so that nothing flashes. After that it would be confusing.
        let app = Rc::clone(self);
        glib::timeout_add_local_once(PATIENCE, move || {
            let is_late = {
                let choices = app.choices.borrow();
                app.dots.borrow_mut().look.take_if(|look| !look.is_for(&choices.dots)).is_some()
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
            let wants_inspection = look.is_offered() && look.cautions.is_none() && look.problem.is_none();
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
        let (app, stop, name) = (Rc::clone(self), cancel.clone(), folder.name.clone());
        background(
            move || Ok(dots.inspect(&name, &cancel)),
            move |cautions| {
                // After a stop, only a part of the files was read.
                if stop.is_cancelled() {
                    return;
                }
                if let Some(look) = &mut app.dots.borrow_mut().look
                    && look.folder == folder
                {
                    match cautions {
                        Ok(cautions) => look.cautions = Some(cautions),
                        Err(error) => look.problem = Some(Problem::of(&error)),
                    }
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
            (choice.folder, choice.version, choice.is_first) = (folder, version, false);
        }
        self.dots_changed(What::CHOICE);
        self.look_into_folder();
    }
}

/// What GitHub says about who is signed in. That can take as long as the network needs.
fn login(server: &Server) -> Login {
    if !server.is_for_gh() {
        return Login::default();
    }
    let github = GitHub::default();
    Login { account: github.account(), is_private: github.is_private(server) }
}
