//! The new system is built. Before anything happens, this says what it brings.

use std::{collections::BTreeMap, rc::Rc};

use gtk::prelude::*;

use super::{
    super::{
        App,
        bar::{Action, Bar},
        pane::Pane,
        sheets,
        widgets::paragraph,
        words,
    },
    brings,
    names::{Entry, Names},
    notice,
    stage::Stage,
};
use crate::engine::{
    nixlog::figure,
    prepare::Prepared,
    store,
    store::{Changes, Kind},
    switches::Values,
};

/// Writes below the steps what comes with the new system.
pub fn show(stage: &Stage, prepared: &Prepared, is_current: bool) {
    let mut parts: Vec<gtk::Widget> = Vec::new();
    let mut say = |symbol: &str, title: &str, text: &str, is_bad: bool| {
        parts.push(notice(symbol, title, text, is_bad).upcast());
    };
    if !is_current {
        let text = "Build it again, so that nothing you changed gets lost.";
        say("alert", "The configuration has changed since then", text, true);
    }
    for warning in &prepared.warnings {
        say("alert", warning, "", true);
    }
    if is_current && prepared.needs_restart {
        let text = "The kernel or another basic part is new. You can switch now, but it is complete after a restart.";
        say("power", "It takes a restart", text, false);
    }
    if prepared.is_same {
        let text = if prepared.updated.is_empty() {
            "The configuration leads to the system that is running already."
        } else {
            "The new sources lead to the system that is running already."
        };
        parts.push(paragraph(text, &["dim"]).upcast());
        return stage.close("Nothing changes", &parts, None);
    }
    parts.push(changes(prepared).upcast());
    stage.set_about(store::split_name(&prepared.system).1);
    stage.close("Your new system is ready", &parts, Some(glance(&prepared.changes)));
}

fn changes(prepared: &Prepared) -> Pane {
    let (pane, list) = (Pane::new("What changes"), brings::list(prepared));
    pane.set_vexpand(true);
    pane.set_content(&list.widget);
    if list.is_empty() {
        pane.say(Some(paragraph("Every package keeps its version.", &["dim"]).upcast_ref()));
    }
    pane
}

fn glance(changes: &Changes) -> Pane {
    let (pane, names) = (Pane::new("At a glance"), Names::plain());
    let rows = glances(changes);
    names.set_rows(rows.len());
    names.show(rows);
    pane.add_row(&names);
    pane
}

/// Only what there is something of. Most of it has no version, and no row because of that.
fn glances(changes: &Changes) -> Vec<Entry> {
    let counts = [
        ("Changed", "", changes.count(Kind::Updated)),
        ("New", "", changes.count(Kind::Added)),
        ("Removed", "", changes.count(Kind::Removed)),
        ("Built again", "same version", changes.count(Kind::Rebuilt)),
        ("Settings files", "changed", changes.settings),
    ];
    let counts = counts.into_iter().filter(|(.., count)| *count > 0);
    let counts = counts.map(|(name, detail, count)| Entry::new(name, detail, figure(count)));
    let growth = Some(words::growth(changes.growth)).filter(|growth| !growth.is_empty());
    counts.chain(growth.map(|growth| Entry::new("System size", "", growth))).collect()
}

/// What can be done with the new system.
pub fn answers(app: &Rc<App>, prepared: &Prepared, is_current: bool) -> Bar {
    let mut bar = Bar::new(format!("Built {}", words::ago(prepared.created)), "Nothing has changed yet");
    let is_empty = prepared.is_same && prepared.sources().is_empty();
    if !is_empty {
        let asking = Rc::clone(app);
        let discard = Action::new("", "Discard", move || {
            let discarding = Rc::clone(&asking);
            let text = "Your system stays as it is. You can build it again at any time.";
            sheets::confirm(&asking, "Discard the new system?", text, "Discard", move || {
                discarding.discard()
            });
        });
        bar = bar.action(discard.quiet());
    }
    if !is_current {
        // The new one takes over everything that this one has changed.
        let building = Rc::clone(app);
        let build = move || building.prepare(BTreeMap::new(), Values::new(), Vec::new());
        return bar.action(Action::new("refresh", "Build again", build).best());
    }
    if prepared.is_same {
        let keeping = Rc::clone(app);
        let text = if is_empty { "Done" } else { "Keep the new sources" };
        return bar.action(Action::new("check", text, move || keeping.keep()).best());
    }
    let switch = |now: bool| {
        let (switching, wanted) = (Rc::clone(app), prepared.clone());
        let run = move || switching.activate(wanted.clone(), now);
        if now {
            Action::new("play", "Switch now", run)
        } else {
            Action::new("power", "Use after restart", run).short("After restart")
        }
    };
    // The best one comes last.
    let now_is_best = !prepared.needs_restart;
    bar.action(switch(!now_is_best)).action(switch(now_is_best).best())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_there_is_something_of() {
        let changes = Changes { settings: 3, growth: -2_000_000, ..Changes::default() };
        let rows = glances(&changes);
        let rows: Vec<_> = rows.iter().map(|row| (&*row.name, &*row.about)).collect();
        assert_eq!(rows[0], ("Settings files", "3"));
        assert_eq!((rows.len(), rows[1].0), (2, "System size"));
        assert!(glances(&Changes::default()).is_empty());
    }
}
