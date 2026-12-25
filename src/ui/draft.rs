//! What is chosen on the pages Programs and System and not built yet. One build takes all of it, so the bar says the same
//! on both of them.

use std::{collections::BTreeMap, rc::Rc};

use gtk::glib;

use super::{
    App,
    bar::{Action, Bar},
    page::{Page, What},
    system,
    widgets::background,
    words,
};
use crate::engine::{
    draft::Wanted,
    explain::Problem,
    lists::{self, Lists},
    switches::{Catalog, Effect},
};

impl App {
    /// Takes one more step. Nothing is written before a build, but whether it can be written is found out at once.
    pub(super) fn want(self: &Rc<Self>, change: impl FnOnce(&mut Wanted)) {
        self.choices.borrow_mut().draft.change(change);
        self.draft_changed();
        self.try_lists();
    }

    fn undo(self: &Rc<Self>) {
        self.choices.borrow_mut().draft.undo();
        self.draft_changed();
    }

    fn draft_changed(self: &Rc<Self>) {
        self.settle_draft();
        let result = self.choices.borrow().draft.remember();
        if let Err(error) = result {
            self.tell(format!("This is lost when the window closes: {error}"), true);
        }
        // Whatever was clicked is still in the middle of that.
        let app = Rc::clone(self);
        glib::idle_add_local_once(move || app.changed_on(&[Page::Programs, Page::System], What::CHOICE));
    }

    /// Forgets what the configuration says by now.
    pub(super) fn settle_draft(&self) {
        let data = self.data.borrow();
        self.choices.borrow_mut().draft.settle(&data.switches, data.home.lists());
    }

    /// Takes steps back that cannot be written, and says why.
    fn try_lists(self: &Rc<Self>) {
        let (place, wanted, changes) = {
            let (data, choices) = (self.data.borrow(), self.choices.borrow());
            let (Some(place), Some(lists)) = (data.place.clone(), data.home.lists()) else { return };
            let wanted = choices.draft.now().clone();
            let changes = wanted.changes(lists);
            (place, wanted, changes)
        };
        if changes.is_empty() {
            return;
        }
        let app = Rc::clone(self);
        background(
            move || lists::plan(&place, &changes).map(drop),
            move |result| {
                let Err(error) = result else { return };
                // Another step came in the meantime, and with it another try.
                if *app.choices.borrow().draft.now() != wanted {
                    return;
                }
                let problem = Problem::of(&error);
                app.tell(format!("{problem}. {}", problem.text()), true);
                app.undo();
                app.try_lists();
                // Perhaps somebody has changed the file, and the page still shows how it was.
                app.load(false);
            },
        );
    }

    /// Builds what the configuration says, together with everything that is chosen here.
    pub(super) fn build_again(self: &Rc<Self>) {
        let (switches, programs) = {
            let (data, choices) = (self.data.borrow(), self.choices.borrow());
            let wanted = choices.draft.now();
            let programs = data.home.lists().map(|lists| wanted.changes(lists)).unwrap_or_default();
            (wanted.switches.clone(), programs)
        };
        self.prepare(BTreeMap::new(), switches, programs);
    }

    /// What the bar says on this page as long as something is not built, or built and not in use.
    pub(super) fn draft_bar(self: &Rc<Self>, page: Page) -> Option<Bar> {
        let (data, choices) = (self.data.borrow(), self.choices.borrow());
        let wanted = choices.draft.now();
        if wanted.count() == 0 && data.prepared.is_some() && data.is_current {
            let app = Rc::clone(self);
            let review = Action::new("", "Review", move || app.go(Page::Activity));
            let bar = Bar::new("A new system is ready", "It is built and waits for you");
            return Some(bar.action(review.best().ready(!self.is_working())));
        }
        // Somebody has written these into the files already.
        let lists = data.home.lists().into_iter();
        let written = lists.flat_map(Lists::not_built).filter(|name| !wanted.programs.contains_key(*name));
        let switches = data.pending().filter(|name| !wanted.switches.contains_key(*name));
        let written = written.count() + switches.count();
        let detail = match (wanted.count(), written) {
            (0, 0) => return None,
            (0, _) => "Already in your configuration".to_string(),
            (_, 0) => in_words(wanted, page, data.catalog.as_ref()),
            _ => format!("{}, {written} already in the files", in_words(wanted, page, data.catalog.as_ref())),
        };
        let count = words::count(wanted.count() + written, "change");
        let mut bar = Bar::new(format!("{count}, not built"), detail);
        if wanted.count() > 0 {
            let app = Rc::clone(self);
            let undo = Action::new("restore", "Undo", move || {
                app.hush();
                app.undo();
            });
            bar = bar.action(undo.quiet().hint("Takes the last change back").ready(!self.is_working()));
        }
        let app = Rc::clone(self);
        let build = Action::new("box", "Rebuild", move || app.build_again());
        let hint = "Builds all of them at once. Your system stays as it is until you switch (Ctrl+B)";
        Some(bar.action(build.best().hint(hint).ready(!self.is_working())))
    }
}

/// Names what belongs to the page, and counts the rest.
fn in_words(wanted: &Wanted, page: Page, catalog: Option<&Catalog>) -> String {
    let is_system = page == Page::System;
    let mut parts: Vec<String> = Vec::new();
    match wanted.programs.len() {
        0 => {}
        count if is_system => parts.push(format!("{} on Programs", words::count(count, "program"))),
        _ => parts.extend(wanted.programs.keys().cloned()),
    }
    match wanted.switches.len() {
        0 => {}
        count if !is_system => parts.push(format!("{} on System", words::count(count, "switch"))),
        _ => {
            let switches = wanted.switches.iter();
            let words = switches.map(|(key, value)| format!("{}: {}", system::title(key), value.text()));
            parts.splice(0..0, words);
        }
    }
    let effect = catalog.and_then(|catalog| wanted.switches.keys().map(|key| catalog.effect(key)).max());
    let when = match effect.unwrap_or_default() {
        Effect::Now => "",
        Effect::Relogin => ". Needs a new login",
        Effect::Reboot => ". Needs a restart",
    };
    parts.join(", ") + when
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{draft::Wish, switches::Value};

    #[test]
    fn each_page_names_its_own() {
        let mut wanted = Wanted::default();
        for name in ["mpv", "vlc"] {
            wanted.programs.insert(name.into(), Wish { line: None, allow: None });
        }
        assert_eq!(in_words(&wanted, Page::Programs, None), "mpv, vlc");
        assert_eq!(in_words(&wanted, Page::System, None), "2 programs on Programs");
        wanted.switches.insert("apps.office".into(), Value::Switch(true));
        assert_eq!(in_words(&wanted, Page::Programs, None), "mpv, vlc, 1 switch on System");
        assert_eq!(in_words(&wanted, Page::System, None), "Apps: office: On, 2 programs on Programs");
    }
}
