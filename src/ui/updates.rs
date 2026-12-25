//! What is new, which part of it to take, and what comes with that.

mod cost;
mod packages;
mod sources;

use std::{collections::BTreeMap, rc::Rc};

use gtk::{Align, prelude::*};

use super::{
    App,
    arrangement::Arrangement,
    bar::{Action, Bar},
    head::Head,
    mosaic::Plan,
    page::{Living, Page, What},
    widgets::{button, column, empty},
    words,
};
use crate::engine::{check::State, preview::Preview, switches::Values};
use cost::Cost;
pub use packages::Choice;
use packages::Packages;
use sources::Sources;
pub use sources::Way;

/// Sources, packages and what it takes.
const PLANS: [Plan; 2] =
    [Plan { from: 700.0, map: &["SSSSPPPPPPP", "ccccPPPPPPP"] }, Plan { from: 0.0, map: &["=", "*"] }];

pub struct Updates {
    app: Rc<App>,
    /// The panes, or the question where the configuration is.
    whole: gtk::Stack,
    head: Head,
    sources: Sources,
    cost: Cost,
    packages: Packages,
}

impl Updates {
    pub fn new(app: &Rc<App>) -> Self {
        let (sources, cost, packages) = (Sources::new(app), Cost::new(app), Packages::new(app));
        let checking = Rc::clone(app);
        let hint = "Look for updates (Ctrl+R)";
        let head = Head::new().action("refresh", "Check", hint, move || checking.check());
        let panes = Arrangement::new(app, Page::Updates, &PLANS);
        panes.set_head(&head.widget);
        panes.put('s', "Sources", &sources.pane);
        panes.put('c', "What it takes", &cost.pane);
        panes.put('p', "Packages", &packages.pane);
        let whole = gtk::Stack::new();
        whole.add_named(&panes.widget(), Some("panes"));
        whole.add_named(&nowhere(app), Some("nowhere"));
        Self { app: Rc::clone(app), whole, head, sources, cost, packages }
    }

    fn show_head(&self) {
        let (data, busy) = (self.app.data.borrow(), &self.app.busy);
        let failed = data.watched().filter(|input| matches!(data.state(input), State::Failed(_))).count();
        let asked = match () {
            () if !data.is_loaded => Asked::Loading,
            () if busy.silent.get() => Asked::Nobody,
            () if data.check.time == 0 && busy.checking.get() => Asked::Loading,
            () if data.check.time == 0 => Asked::Never,
            () => Asked::Answered { failed },
        };
        let checked = match data.check.time {
            0 => String::new(),
            time => format!("Checked {}", words::ago(time)),
        };
        self.head.show(&title(data.news().len(), &asked), &checked);
        self.head.set_busy(busy.checking.get());
    }
}

impl Living for Updates {
    fn widget(&self) -> gtk::Widget {
        self.whole.clone().upcast()
    }

    fn update(&self, _: What) {
        let app = &self.app;
        let is_nowhere = {
            let data = app.data.borrow();
            data.is_loaded && data.place.is_none()
        };
        self.whole.set_visible_child_name(if is_nowhere { "nowhere" } else { "panes" });
        self.show_head();
        self.sources.update(app);
        self.cost.update(app);
        self.packages.update(app);
    }

    /// What would happen, and the button that does it.
    fn bar(&self) -> Bar {
        let app = &self.app;
        let data = app.data.borrow();
        if data.place.is_none() {
            return Bar::default();
        }
        let (chosen, news) = (app.chosen_updates(), data.news());
        let is_waiting = data.prepared.is_some() && !app.is_working();
        let bar = match chosen.len() {
            _ if is_waiting => Bar::new("A new system is ready", "It is built and waits for you"),
            0 => Bar::new("Your configuration", "Builds what it says now, with the sources you have"),
            count => {
                let title = format!("{count} of {}", words::count(news.len(), "source"));
                Bar::new(title, in_short(app.fitting_preview().as_deref()))
            }
        };
        let working = Rc::clone(app);
        let build = if chosen.is_empty() {
            let run = move || working.prepare(BTreeMap::new(), Values::new(), Vec::new());
            Action::new("box", "Rebuild", run)
        } else {
            let (text, short) = match chosen.len() {
                1 => (format!("Update {}", chosen.keys().next().map_or("", String::as_str)), "Update"),
                count if count == news.len() => ("Update all".into(), "Update all"),
                count => (format!("Update {}", words::count(count, "source")), "Update"),
            };
            let run = move || working.prepare(working.chosen_updates(), Values::new(), Vec::new());
            Action::new("download", text, run).short(short)
        };
        let build = build.hint("Your system stays as it is until you switch").ready(!app.is_working());
        if is_waiting {
            let showing = Rc::clone(app);
            let review = Action::new("", "Review", move || showing.go(Page::Activity));
            bar.action(build).action(review.best())
        } else {
            bar.action(if chosen.is_empty() { build } else { build.best() })
        }
    }
}

/// How the last question to the sources went.
enum Asked {
    Loading,
    Never,
    /// Most likely there is no network.
    Nobody,
    Answered {
        failed: usize,
    },
}

fn title(news: usize, asked: &Asked) -> String {
    match (news, asked) {
        (1.., _) => words::count(news, "update"),
        (_, Asked::Loading) => "Updates".into(),
        (_, Asked::Never) => "Not checked yet".into(),
        (_, Asked::Nobody) => "No source has answered".into(),
        (_, Asked::Answered { failed: 0 }) => "Everything is up to date".into(),
        (_, Asked::Answered { failed }) => {
            format!("{} did not answer", words::count(*failed, "source"))
        }
    }
}

/// "about 124 packages, 512 MB"
fn in_short(preview: Option<&Preview>) -> String {
    let Some(preview) = preview else { return "Finding out which packages change".into() };
    let count = words::count(preview.changes.list.len(), "package");
    match &preview.exact {
        Some(exact) if exact.download > 0 => format!("{count}, {}", words::size(exact.download)),
        Some(_) => count,
        None if preview.changes.list.is_empty() => "Nobody knows yet which packages change".into(),
        None => format!("about {count}"),
    }
}

fn nowhere(app: &Rc<App>) -> gtk::Box {
    let whole = column(0.0);
    whole.set_valign(Align::Center);
    whole.append(&empty(
        "folder",
        "Where is your configuration?",
        "This needs the folder with the flake.nix of your system.",
    ));
    let choosing = Rc::clone(app);
    let choose = button("settings", "Open settings", &["primary"], move || choosing.go(Page::Settings));
    choose.set_halign(Align::Center);
    whole.append(&choose);
    whole
}

/// Another part of the updates is chosen.
fn choice_changed(app: &Rc<App>) {
    app.look_ahead();
    app.changed(What::CHOICE);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{
        preview::Exact,
        store::{Change, Changes, Kind},
    };

    #[test]
    fn nothing_is_up_to_date_without_an_answer() {
        let answered = |failed| Asked::Answered { failed };
        assert_eq!(title(7, &answered(1)), "7 updates");
        assert_eq!(title(1, &Asked::Nobody), "1 update");
        assert_eq!(title(0, &answered(0)), "Everything is up to date");
        assert_eq!(title(0, &answered(1)), "1 source did not answer");
        assert_eq!(title(0, &Asked::Nobody), "No source has answered");
        assert_eq!(title(0, &Asked::Never), "Not checked yet");
    }

    #[test]
    fn the_bar_says_what_is_known() {
        let change = Change {
            name: "mpv".into(),
            kind: Kind::Updated,
            before: "1".into(),
            after: "2".into(),
            growth: 0,
            is_chosen: true,
        };
        let known = |list: &[Change], exact| Preview {
            changes: Changes { list: list.to_vec(), ..Changes::default() },
            exact,
            ..Preview::default()
        };
        assert_eq!(in_short(None), "Finding out which packages change");
        assert_eq!(in_short(Some(&known(&[], None))), "Nobody knows yet which packages change");
        assert_eq!(in_short(Some(&known(std::slice::from_ref(&change), None))), "about 1 package");
        let exact = Exact { download: 5_000_000, ..Exact::default() };
        assert_eq!(in_short(Some(&known(&[change], Some(exact)))), "1 package, 5.0 MB");
    }
}
