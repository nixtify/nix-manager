//! The bar of the page: what waits here and there, and the three ways to change that.

use std::rc::Rc;

use super::{
    super::{
        App,
        activity::sentence,
        bar::{Action, Bar},
        jobs::Job,
        widgets::copy_text,
        words,
    },
    known::{Choice, Known},
};
use crate::engine::{
    dots::{Change, Direction, State},
    history::Task,
};

/// The bar for what is known right now.
pub fn bar(app: &Rc<App>) -> Bar {
    let known = app.dots.borrow();
    let job = app.job.borrow();
    let own = job.as_ref().filter(|job| job.is_in_place());
    if let Some(job) = own.filter(|job| job.task == Task::SignIn) {
        return signing_in(app, &known, job);
    }
    let Some(state) = &known.state else { return Bar::new("Dots", "Looking at your folders") };
    let choices = app.choices.borrow();
    let (title, detail) = match own {
        Some(job) => (job.title.clone(), sentence(&job.live.lock())),
        None => words_for(&known, state, &choices.dots),
    };
    let bar = Bar::new(title, detail);
    if known.needs_login() {
        let signing = Rc::clone(app);
        let sign_in = Action::new("link", "Sign in to GitHub", move || signing.sign_in()).short("Sign in");
        return bar.action(sign_in.best().ready(job.is_none()));
    }
    let hurdle = if job.is_some() && own.is_none() {
        Some("Something else is running".to_string())
    } else {
        hurdle(state, &choices.dots)
    };
    let action = |symbol, text: &str, direction: Direction, hint: &str| {
        let (syncing, blocked) = (Rc::clone(app), hurdle.clone().or_else(|| nothing(direction, state)));
        let hint = blocked.clone().unwrap_or_else(|| hint.into());
        Action::new(symbol, text, move || syncing.sync_dots(direction))
            .ready(blocked.is_none() && own.is_none())
            .hint(hint)
    };
    let get =
        action("download", "Get", Direction::Get, "Brings what is new to this computer, and sends nothing");
    let send = action("up", "Send", Direction::Send, "Sends what has changed here, and changes no file");
    let sync =
        action("refresh", "Sync now", Direction::Both, "Gets what is new, then sends what has changed here");
    bar.action(get.short("")).action(send.short("")).action(sync.best().busy(own.is_some()))
}

/// While somebody enters the code on the page of GitHub.
fn signing_in(app: &Rc<App>, known: &Known, job: &Job) -> Bar {
    let stopping = Rc::clone(app);
    let cancel = Action::new("close", "Cancel", move || stopping.stop()).quiet();
    let cancel = cancel.ready(!job.cancel.is_cancelled());
    let Some(invitation) = &known.invitation else {
        return Bar::new("Signing in to GitHub", "Asking for a code").action(cancel);
    };
    let (copying, code) = (Rc::clone(app), invitation.code.clone());
    let copy = Action::new("copy", "Copy", move || {
        copy_text(&code);
        copying.tell("Copied", false);
    });
    let (opening, invitation) = (Rc::clone(app), invitation.clone());
    let open = Action::new("next", "Copy and open GitHub", move || {
        copy_text(&invitation.code);
        opening.open_page(&invitation.address);
    });
    Bar::new("Waiting for GitHub", "The code is good for a quarter of an hour")
        .action(cancel)
        .action(copy.short(""))
        .action(open.short("Open GitHub").best())
}

/// What waits here and there, and when the server was asked.
fn words_for(known: &Known, state: &State, choice: &Choice) -> (String, String) {
    if let Some(problem) = &state.problem {
        return (problem.title.clone(), problem.text());
    }
    let traffic = &state.traffic;
    if known.needs_login() {
        return match traffic.unsent.len() {
            0 => (
                "Nothing waits here".into(),
                "What is new on the server cannot be seen without a login".into(),
            ),
            count => (format!("{} here", waiting(count)), "Nothing gets lost until you sign in".into()),
        };
    }
    let open = traffic.conflicts.iter().filter(|file| !choice.winners.contains_key(*file)).count();
    let title = match (open, traffic.conflicts.len()) {
        (0, 0) => both(&traffic.unsent, &traffic.waiting),
        (0, _) => return ("Every file has an answer".into(), "Sync now goes on with them".into()),
        (1, _) => return ("One file needs you".into(), "It was changed on both computers".into()),
        (count, _) => {
            return (format!("{count} files need you"), "They were changed on both computers".into());
        }
    };
    (title, answered(known, state))
}

/// "3 changes wait"
fn waiting(count: usize) -> String {
    if count == 1 { "1 change waits".into() } else { format!("{count} changes wait") }
}

/// "3 changes here, 1 from laptop"
fn both(unsent: &[Change], waiting: &[Change]) -> String {
    let here = || words::count(unsent.len(), "change");
    match (unsent.len(), waiting.len()) {
        (0, 0) => "Everything is the same".into(),
        (_, 0) => format!("{} here", here()),
        (0, count) => format!("{} {}", words::count(count, "change"), source(waiting)),
        (_, count) => format!("{} here, {count} {}", here(), source(waiting)),
    }
}

/// "from laptop", or "from others" if there is more than one.
pub fn source(waiting: &[Change]) -> String {
    let mut names = waiting.iter().map(|change| change.by.as_ref().and_then(|commit| commit.computer()));
    let first = names.next().flatten();
    match first.filter(|first| names.all(|name| name == Some(first))) {
        Some(name) => format!("from {name}"),
        None => "from others".into(),
    }
}

/// How the last question to the server went.
fn answered(known: &Known, state: &State) -> String {
    let when = |start: &str| match state.asked {
        Some(time) => format!("{start} {}", words::ago(time)),
        None => "The server was never asked".into(),
    };
    match (&known.said, &known.refusal) {
        _ if known.is_asking => "Asking the server".into(),
        (_, Some(refusal)) => format!("{}. {}", refusal.problem.title, when("Last answer")),
        // Until somebody asks again.
        (Some((said, time)), None) if state.asked.is_none_or(|asked| asked <= *time) => {
            format!("{said}, {}", words::ago(*time))
        }
        (_, None) => when("The server was asked"),
    }
}

/// Why nothing can go in any direction right now.
fn hurdle(state: &State, choice: &Choice) -> Option<String> {
    if let Some(problem) = &state.problem {
        return Some(problem.title.clone());
    }
    let is_open = state.traffic.conflicts.iter().any(|file| !choice.winners.contains_key(file));
    is_open.then(|| "Choose first which version of each file stays".into())
}

/// Why this direction alone would do nothing. Both together always ask the server.
fn nothing(direction: Direction, state: &State) -> Option<String> {
    let (is_empty, why) = match direction {
        Direction::Get => (state.traffic.waiting.is_empty(), "There is nothing new"),
        Direction::Send => (state.traffic.unsent.is_empty(), "There is nothing to send"),
        Direction::Both => return None,
    };
    is_empty.then(|| why.into())
}
