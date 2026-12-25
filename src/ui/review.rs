//! The new system is built. Before anything happens, this says what it brings.

use std::rc::Rc;

use gtk::prelude::*;

use super::{
    App,
    activity::notice,
    bar::{Action, Bar},
    brings,
    numbers::Figures,
    pane::Pane,
    sheets,
    stage::Stage,
    widgets::{label, paragraph},
    words,
};
use crate::engine::{prepare::Prepared, store, store::Kind};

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
    } else {
        parts.extend(changes(prepared));
        stage.set_about(store::split_name(&prepared.system).1);
    }
    stage.close(if prepared.is_same { "Nothing changes" } else { "Your new system is ready" }, &parts);
}

fn changes(prepared: &Prepared) -> [gtk::Widget; 2] {
    let changes = &prepared.changes;
    let figures = Figures::new();
    let count = |kind: Kind, name: &'static str| (changes.count(kind).to_string(), name);
    figures.show(&[
        count(Kind::Updated, "changed"),
        count(Kind::Added, "new"),
        count(Kind::Removed, "removed"),
    ]);

    let pane = Pane::new("What changes");
    pane.set_vexpand(true);
    let growth = words::growth(changes.growth);
    if !growth.is_empty() {
        pane.set_aside(&label(&format!("{growth} on the disk"), &["mono", "quiet"]));
    }
    let list = brings::list(prepared);
    pane.set_content(&list.widget);
    let rest = rest(prepared);
    if list.is_empty() {
        pane.say(Some(paragraph(&rest, &["dim"]).upcast_ref()));
    } else if !rest.is_empty() {
        pane.add_row(&paragraph(&rest, &["caption"]));
    }
    [figures.row.upcast(), pane.upcast()]
}

/// What has no version, and no row because of that.
fn rest(prepared: &Prepared) -> String {
    let (rebuilt, settings) = (prepared.changes.count(Kind::Rebuilt), prepared.changes.settings);
    let mut rest = Vec::new();
    if rebuilt > 0 {
        rest.push(format!("{} built again in the same version", words::count(rebuilt, "package")));
    }
    if settings > 0 {
        rest.push(words::count(settings, "changed settings file"));
    }
    words::sentence(&rest.join(", "))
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
        let (updates, switches) = (app.chosen_updates(), prepared.switches.clone());
        let building = Rc::clone(app);
        let build = move || building.prepare(updates.clone(), switches.clone(), Vec::new());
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
