//! A job did not work. It stops at the step where that happened, which says why and what helps.

use std::rc::Rc;

use gtk::prelude::*;

use super::{
    super::{
        App,
        bar::{Action, Bar},
        jobs::Finished,
        pane::Pane,
        widgets::{column, paragraph},
        words,
    },
    stage::Stage,
};
use crate::{
    engine::{explain::Again, live::StepState},
    view::jobs::{Way, ways},
};

/// Says why, below the step where it stopped.
pub fn show(app: &App, stage: &Stage, finished: &Finished) {
    let Finished { problem, changed, live, .. } = finished;
    let at = {
        let mut state = live.lock();
        // Something can also go wrong before the first step.
        let at = state.steps.iter().position(|step| step.state == StepState::Failed).unwrap_or(0);
        if let Some(step) = state.steps.get_mut(at) {
            step.state = StepState::Failed;
        }
        stage.show(&state, app.settings.borrow().jobs.detail);
        // Now only the reason counts, and what a build said has long lines.
        stage.without_side();
        at
    };
    let said = column(6.0);
    said.append(&paragraph(&problem.title, &["figure"]));
    let changed = changed.map(|changed| changed.sentence().to_string()).unwrap_or_default();
    for text in [problem.text(), changed].iter().filter(|text| !text.is_empty()) {
        said.append(&paragraph(text, &["dim"]));
    }
    let mut parts: Vec<gtk::Widget> = vec![said.upcast()];
    if !problem.excerpt.is_empty() {
        let text = paragraph(&problem.excerpt, &["excerpt"]);
        text.set_selectable(true);
        text.set_valign(gtk::Align::Start);
        let pane = Pane::new("What it said");
        pane.set_content(&text);
        parts.push(pane.upcast());
    }
    stage.say_instead(at, &parts);
}

/// What can be done about it. The last one is what helps most.
pub fn answers(app: &Rc<App>, finished: &Finished) -> Bar {
    let Finished { title, task, problem, from, time, .. } = finished;
    let (closing, page) = (Rc::clone(app), *from);
    let bar = Bar::new(title, words::moment(*time))
        .action(Action::new("", "Close", move || closing.dismiss(page)).quiet());
    let copying = Rc::clone(app);
    let copy = Action::new("copy", "Copy", move || copying.copy_report()).hint(app.about_report());
    let ways = ways(task, problem, app.data.borrow().home.lists());
    // Where it is narrow, the others keep their symbols, so that this one has room for words.
    let is_long = matches!(ways.first(), Some(Way::Around(_)));
    let short = |action: Action| if is_long { action.short("") } else { action };
    let mut actions: Vec<Action> = ways.into_iter().map(|way| action(app, way)).collect();
    // Another try is no use while everything is as it was. Then somebody else may know more.
    let is_no_use = problem.again == Again::AfterChange && actions.len() == 1 && !is_long;
    if actions.is_empty() || is_no_use {
        return actions.into_iter().fold(bar, Bar::action).action(copy.best());
    }
    let best = actions.remove(0).best();
    let rest = [copy].into_iter().chain(actions.into_iter().rev()).map(short);
    rest.fold(bar, Bar::action).action(best)
}

fn action(app: &Rc<App>, way: Way) -> Action {
    // A moment after the start, the program does not know yet what there is to try.
    let is_ready = app.data.borrow().is_loaded;
    let (app, text) = (Rc::clone(app), way.text());
    let symbol = match way {
        Way::Around(_) => "",
        Way::Others(_) => "download",
        Way::Anyway(_) => "next",
        Way::Again(_) => "refresh",
    };
    let hints = match &way {
        Way::Around(detour) => {
            let them = if detour.programs.len() == 1 { "it" } else { "them" };
            Some((format!("Go on without {them}"), detour.hint()))
        }
        _ => None,
    };
    let action = Action::new(symbol, text, move || match way.clone() {
        Way::Around(detour) => app.go_around(detour),
        Way::Others(task) | Way::Anyway(task) | Way::Again(task) => app.again(task),
    });
    let action = action.ready(is_ready);
    match hints {
        Some((short, hint)) => action.short(short).hint(hint),
        None => action,
    }
}
