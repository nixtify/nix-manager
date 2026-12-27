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
use crate::engine::{explain::Again, history::Task, live::StepState, without::Detour};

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
    if *task == Task::Unknown {
        return bar.action(copy.best());
    }
    // A moment after the start, the program does not know yet what there is to try.
    let is_ready = app.data.borrow().is_loaded;
    let once_more = |symbol: &'static str, text: &str, task: Task| {
        let trying = Rc::clone(app);
        Action::new(symbol, text, move || trying.again(task.clone())).ready(is_ready)
    };
    let again = once_more("refresh", "Try again", task.clone());
    let others = problem.source.as_ref().and_then(|source| task.without(source));
    let others = others.map(|others| once_more("download", "Update the others", others));
    let anyway = |doubt| task.despite(doubt).map(|task| once_more("next", "Go on anyway", task));
    let detour = app.data.borrow().home.lists().and_then(|lists| Detour::of(problem, task, lists));
    if let Some(detour) = detour {
        let going = Rc::clone(app);
        let them = if detour.programs.len() == 1 { "it" } else { "them" };
        let (text, hint) = (detour.text(), detour.hint());
        let around = Action::new("", text, move || going.go_around(detour.clone())).ready(is_ready);
        let anyway = match problem.again {
            Again::Despite(doubt) => anyway(doubt),
            _ => None,
        };
        // Where it is narrow, the others keep their symbols, so that this one has room for words.
        let rest = [Some(copy), others, anyway, Some(again)].into_iter().flatten().map(|one| one.short(""));
        let around = around.short(format!("Go on without {them}")).hint(hint);
        return rest.fold(bar, Bar::action).action(around.best());
    }
    match (problem.again, others) {
        (Again::AfterChange, None) => bar.action(again).action(copy.best()),
        (Again::AfterChange, Some(others)) => bar.action(copy).action(again).action(others.best()),
        (Again::Despite(doubt), others) => {
            let bar = others.into_iter().chain(anyway(doubt)).fold(bar.action(copy), Bar::action);
            bar.action(again.best())
        }
        (Again::Helps, others) => others.into_iter().fold(bar.action(copy), Bar::action).action(again.best()),
    }
}
