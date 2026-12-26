//! What is new, which part of it to take, and what comes with that.

mod cost;
mod packages;
mod sources;

use std::{rc::Rc, time::Duration};

use gtk::{Align, prelude::*};

use super::{
    App,
    arrangement::Arrangement,
    bar::{Action, Bar},
    head::Head,
    mosaic::Plan,
    outlook::Outlook,
    page::{Living, Page, What},
    widgets::{button, column, empty},
    words,
};
use crate::engine::{nixlog::duration, preview::Preview, switches::Values};
use cost::Cost;
pub use packages::Choice;
use packages::Packages;
use sources::Sources;
pub use sources::Way;

/// What it takes, the sources and the packages. The first answers what everybody asks, so it always stands at the top.
const PLANS: [Plan; 2] =
    [Plan { from: 840.0, map: &["ccccPPPPPPP", "SSSSPPPPPPP"] }, Plan { from: 0.0, map: &["c", "=", "*"] }];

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
        panes.put('c', "What it takes", &cost.pane);
        panes.put('s', "Sources", &sources.pane);
        panes.put('p', "Packages", &packages.pane);
        let whole = gtk::Stack::new();
        whole.add_named(&panes.widget(), Some("panes"));
        whole.add_named(&nowhere(app), Some("nowhere"));
        Self { app: Rc::clone(app), whole, head, sources, cost, packages }
    }

    fn show_head(&self) {
        let (data, is_checking) = (self.app.data.borrow(), self.app.busy.checking.get());
        let title = match data.check.time {
            _ if !data.is_loaded => "Updates".into(),
            0 if is_checking => "Updates".into(),
            _ => data.about_sources(),
        };
        let note = match data.check.time {
            0 => String::new(),
            time => {
                let silent = data.watched().filter(|input| data.check.is_silent(&input.origin)).count();
                // Without any news, the title says that.
                let silent = if data.news().is_empty() { 0 } else { silent };
                format!("Checked {}{}", words::ago(time), without_answer(silent, data.check.has_answers()))
            }
        };
        self.head.show(&title, &note);
        self.head.set_busy(is_checking);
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
        self.cost.update();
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
        let is_waiting = data.waiting().is_some() && !app.is_working();
        let bar = match chosen.len() {
            _ if is_waiting => Bar::new("A new system is ready", "It is built and waits for you"),
            0 => Bar::new("Your configuration", "Builds what it says now, with the sources you have"),
            count => {
                let title = format!("{count} of {}", words::count(news.len(), "source"));
                Bar::new(title, brings(app))
            }
        };
        let working = Rc::clone(app);
        let build = if chosen.is_empty() {
            Action::new("box", "Rebuild", move || working.build_again())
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

/// What is known about these sources can be older than the last check.
fn without_answer(silent: usize, has_answers: bool) -> String {
    match silent {
        0 => String::new(),
        _ if !has_answers => ", no answer since".into(),
        count => format!(", {count} did not answer"),
    }
}

/// What the chosen update brings, as far as that is known.
pub fn brings(app: &App) -> String {
    in_short(&app.outlook(), app.fitting_preview().as_deref())
}

/// "about 124 packages, 512 MB"
fn in_short(outlook: &Outlook, preview: Option<&Preview>) -> String {
    let count = |preview: &Preview| words::count(preview.changes.list.len(), "package");
    match (outlook, preview) {
        (Outlook::NothingChosen, _) => "None of them is chosen".into(),
        (Outlook::Failed(_), _) => "This would not work".into(),
        (_, Some(preview @ Preview { exact: Some(exact), .. })) if exact.download > 0 => {
            format!("{}, {}", count(preview), words::size(exact.download))
        }
        (_, Some(preview @ Preview { exact: Some(_), .. })) => count(preview),
        (_, Some(preview)) if !preview.changes.list.is_empty() => format!("about {}", count(preview)),
        (Outlook::Later, _) => "Which packages change is worked out after the job".into(),
        (Outlook::Open, _) => "Which packages change is not worked out".into(),
        _ => "Finding out which packages change".into(),
    }
}

/// What somebody can do about the exact answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Look,
    Stop,
    Again,
}

impl Act {
    fn button(self, app: &Rc<App>, classes: &[&str]) -> gtk::Button {
        let (symbol, text, hint) = match self {
            Self::Look => (
                "search",
                "Work it out",
                "Downloads the new sources and asks Nix. Your system stays as it is",
            ),
            Self::Stop => {
                ("stop", "Stop", "Your system stays as it is, and the update can be started anyway")
            }
            Self::Again => ("refresh", "Try again", "Asks Nix once more"),
        };
        let app = Rc::clone(app);
        let button = button(symbol, text, classes, move || match self {
            Self::Look | Self::Again => app.look_closer(),
            Self::Stop => app.give_up_looking(),
        });
        button.set_tooltip_text(Some(hint));
        button
    }
}

/// How long somebody has to wait for Nix.
fn last_time(took: Option<u64>) -> String {
    let Some(seconds) = took else { return "This can take a minute.".into() };
    // The number and its unit stay in one line.
    let time = duration(Duration::from_secs(seconds)).replace(' ', "\u{a0}");
    format!("It took {time} the last time.")
}

/// What a page says that needs a configuration, as long as there is none.
pub fn nowhere(app: &Rc<App>) -> gtk::Box {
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
        explain::Problem,
        preview::Exact,
        store::{Change, Changes, Kind},
    };

    #[test]
    fn no_answer_is_said() {
        assert_eq!(without_answer(0, true), "");
        assert_eq!(without_answer(1, true), ", 1 did not answer");
        assert_eq!(without_answer(9, false), ", no answer since");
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
        let say = |outlook, preview: &Preview| in_short(&outlook, Some(preview));
        assert_eq!(in_short(&Outlook::Guessing, None), "Finding out which packages change");
        assert_eq!(say(Outlook::Working, &known(&[], None)), "Finding out which packages change");
        assert_eq!(say(Outlook::Open, &known(&[], None)), "Which packages change is not worked out");
        let guess = known(std::slice::from_ref(&change), None);
        assert_eq!(say(Outlook::Open, &guess), "about 1 package");
        assert_eq!(say(Outlook::Working, &guess), "about 1 package");
        let broken = Problem { title: "No network".into(), ..Problem::default() };
        assert_eq!(say(Outlook::Failed(broken), &guess), "This would not work");
        let exact = Exact { download: 5_000_000, ..Exact::default() };
        assert_eq!(say(Outlook::Exact, &known(&[change], Some(exact))), "1 package, 5.0 MB");
    }
}
