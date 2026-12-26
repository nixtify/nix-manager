//! What the chosen update would bring, before anybody starts it: at once as a guess, and then exactly. Nix needs a while
//! for the exact answer. It is asked without being told to where the guess knows nothing, and everywhere if the settings
//! say so.

use std::{cell::Ref, collections::BTreeMap, rc::Rc, sync::Arc, time::Duration};

use super::{
    App,
    page::{Page, What},
    widgets::background,
};
use crate::{
    engine::{
        explain::Problem,
        live::Live,
        preview::{self, Preview},
        status,
    },
    util::Cancel,
};

/// Somebody who ticks one source after another only wants to know about the last choice.
const PAUSE: Duration = Duration::from_millis(700);

/// How the question to Nix stands, for the update that is chosen.
#[derive(Default)]
pub enum Ahead {
    /// Nobody has asked.
    #[default]
    Quiet,
    Working(Cancel),
    /// Somebody did not want to wait for it.
    Stopped,
    /// The update would fail in the same way, so it is good to know that early.
    Failed(Problem),
}

/// What there is to say about the chosen update right now.
#[derive(Clone, Debug, PartialEq)]
pub enum Outlook {
    NothingChosen,
    Guessing,
    /// Nix is working out the exact answer.
    Working,
    /// Nix can say more, but not beside the job that runs now.
    Later,
    /// Nix can say more, if somebody wants that.
    Open,
    Failed(Problem),
    Exact,
}

impl App {
    /// The sources that the next update takes, each with its new revision.
    pub(super) fn chosen_updates(&self) -> BTreeMap<String, String> {
        let choices = self.choices.borrow();
        self.data.borrow().news().into_iter().filter(|(name, _)| !choices.left_out.contains(name)).collect()
    }

    /// What is known about the update as it is chosen right now. While somebody ticks sources, what was known before
    /// stays in `preview` until there is something newer.
    pub(super) fn fitting_preview(&self) -> Option<Ref<'_, Preview>> {
        let updates = self.chosen_updates();
        let fits = |preview: &&Preview| preview.updates == updates;
        Ref::filter_map(self.preview.borrow(), |preview| preview.as_ref().filter(fits)).ok()
    }

    pub(super) fn outlook(&self) -> Outlook {
        if self.chosen_updates().is_empty() {
            return Outlook::NothingChosen;
        }
        match &*self.busy.ahead.borrow() {
            Ahead::Working(_) => return Outlook::Working,
            Ahead::Failed(problem) => return Outlook::Failed(problem.clone()),
            Ahead::Quiet | Ahead::Stopped => {}
        }
        match self.fitting_preview() {
            None => Outlook::Guessing,
            Some(preview) if preview.exact.is_some() => Outlook::Exact,
            Some(_) if self.is_working() => Outlook::Later,
            Some(_) => Outlook::Open,
        }
    }

    /// Finds out which packages the chosen update brings, as far as that is not known yet.
    pub(super) fn look_ahead(self: &Rc<Self>) {
        if self.fitting_preview().is_some() {
            self.look_closer_if_needed();
            return;
        }
        let updates = self.chosen_updates();
        self.stop_looking_ahead();
        if updates.is_empty() {
            self.preview.replace(None);
            self.preview_changed();
            return;
        }
        let inputs = self.data.borrow().inputs.clone();
        let installed = self.slow.borrow().installed.clone();
        let app = Rc::clone(self);
        let wanted = updates.clone();
        background(
            move || {
                let installed = match installed {
                    Some(installed) => installed,
                    None => Arc::new(preview::installed()?),
                };
                let guess = preview::guess(&installed, &inputs, &updates);
                Ok((installed, guess))
            },
            move |result| {
                let guess = result.and_then(|(installed, guess)| {
                    app.slow.borrow_mut().installed = Some(installed);
                    guess
                });
                if app.chosen_updates() != wanted {
                    // Whoever chose something else has asked for that as well.
                    return;
                }
                // Nix can work it out, even if there is nothing to guess from.
                app.show_preview(guess.unwrap_or_else(|error| Preview {
                    updates: wanted,
                    trouble: Some(Problem::of(&error)),
                    ..Preview::default()
                }));
                app.look_closer_if_needed();
                app.preview_changed();
            },
        );
    }

    /// There are newer lists of packages, so it is worth to guess again. What somebody has asked Nix is worth more.
    pub(super) fn forget_guess(&self) {
        if !matches!(*self.busy.ahead.borrow(), Ahead::Quiet) {
            return;
        }
        let mut preview = self.preview.borrow_mut();
        if let Some(guess) = preview.as_mut().filter(|preview| preview.exact.is_none()) {
            guess.updates.clear();
        }
    }

    fn show_preview(&self, preview: Preview) {
        let is_whole = preview.updates.len() == self.data.borrow().news().len();
        if is_whole && (preview.exact.is_some() || !preview.changes.list.is_empty()) {
            status::remember(&preview.updates, preview.changes.list.len());
        }
        self.preview.replace(Some(preview));
    }

    fn look_closer_if_needed(self: &Rc<Self>) {
        let always = self.settings.borrow().updates.exact;
        let is_needed = self
            .fitting_preview()
            .is_some_and(|preview| preview.exact.is_none() && (always || preview.changes.list.is_empty()));
        if is_needed && matches!(*self.busy.ahead.borrow(), Ahead::Quiet) {
            self.ask_nix(PAUSE);
        }
    }

    /// Lets Nix work out the exact list, because somebody wants it.
    pub(super) fn look_closer(self: &Rc<Self>) {
        self.stop_looking_ahead();
        self.ask_nix(Duration::ZERO);
        self.preview_changed();
    }

    /// Nobody wants to wait for the exact list. It is not asked for again until something else is chosen.
    pub(super) fn give_up_looking(self: &Rc<Self>) {
        self.stop_looking_ahead();
        self.busy.ahead.replace(Ahead::Stopped);
        self.preview_changed();
    }

    fn ask_nix(self: &Rc<Self>, pause: Duration) {
        let place = self.data.borrow().place.clone();
        let installed = self.slow.borrow().installed.clone();
        let guess = self.fitting_preview().map(|preview| preview.clone());
        let (Some(place), Some(guess)) = (place, guess) else { return };
        if guess.exact.is_some() || self.is_working() {
            return;
        }
        let cancel = Cancel::default();
        self.busy.ahead.replace(Ahead::Working(cancel.clone()));
        let (app, stopped) = (Rc::clone(self), cancel.clone());
        background(
            move || {
                std::thread::sleep(pause);
                cancel.check()?;
                let installed = installed.map_or_else(|| preview::installed().map(Arc::new), Ok)?;
                let mut exact =
                    preview::exact(&place, &installed, &guess.updates, &Live::default(), &cancel)?;
                exact.add_what_is_here(&guess);
                Ok(exact)
            },
            move |result| {
                // Something else is chosen, or somebody has stopped it.
                if stopped.is_cancelled() {
                    return;
                }
                let ahead = match result {
                    Ok(preview) => {
                        app.data.borrow_mut().exact_took = preview::exact_took();
                        app.show_preview(preview);
                        Ahead::Quiet
                    }
                    Err(error) => Ahead::Failed(Problem::of(&error)),
                };
                app.busy.ahead.replace(ahead);
                app.preview_changed();
            },
        );
    }

    pub(super) fn stop_looking_ahead(&self) {
        if let Ahead::Working(cancel) = self.busy.ahead.take() {
            cancel.cancel();
        }
    }

    fn preview_changed(self: &Rc<Self>) {
        self.changed_on(&[Page::Overview, Page::Updates], What::PREVIEW);
    }
}
