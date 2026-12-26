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
    dots::{Change, Direction, State, others},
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
        (1, _) => return ("One file needs you".into(), "Changed on both sides".into()),
        (count, _) => return (format!("{count} files need you"), "Changed on both sides".into()),
    };
    let detail = match traffic.along.len() {
        count if count > 0 && known.refusal.is_none() && !known.is_asking => {
            format!("{} {} along", others(count), if count == 1 { "comes" } else { "come" })
        }
        _ => answered(known, state),
    };
    (title, detail)
}

/// "3 changes wait"
fn waiting(count: usize) -> String {
    if count == 1 { "1 change waits".into() } else { format!("{count} changes wait") }
}

/// "3 changes here", "1 change from laptop", or for both directions as short as their buttons.
fn both(unsent: &[Change], waiting: &[Change]) -> String {
    match (unsent.len(), waiting.len()) {
        (0, 0) => "Everything is the same".into(),
        (here, 0) => format!("{} here", words::count(here, "change")),
        (0, there) => format!("{} {}", words::count(there, "change"), source(waiting)),
        (here, there) => format!("{here} to send, {there} to get"),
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
        (_, None) => when("Server asked"),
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

#[cfg(test)]
mod tests {
    use super::{super::look::sample, *};
    use crate::engine::{dots::Winner, explain::Problem};

    fn known(state: &State) -> (Known, Choice) {
        let choice = Choice::default();
        (Known { state: Some(state.clone().into()), ..Known::default() }, choice)
    }

    fn title(state: &State) -> String {
        let (known, choice) = known(state);
        words_for(&known, state, &choice).0
    }

    #[test]
    fn the_title_says_what_waits() {
        let mut state = State::default();
        assert_eq!(title(&state), "Everything is the same");
        state.traffic.unsent = vec![sample("a/x", None)];
        assert_eq!(title(&state), "1 change here");
        state.traffic.waiting = vec![sample("b/x", Some("laptop")), sample("b/y", Some("laptop"))];
        assert_eq!(title(&state), "1 to send, 2 to get");
        state.traffic.unsent.clear();
        assert_eq!(title(&state), "2 changes from laptop");
        state.traffic.waiting.push(sample("b/z", Some("desk")));
        assert_eq!(title(&state), "3 changes from others");
        state.traffic.along = vec!["flake.nix".into()];
        let (known, choice) = known(&state);
        assert_eq!(words_for(&known, &state, &choice).1, "1 other file of the configuration comes along");
        state.problem = Some(Problem::new("Broken", ""));
        assert_eq!(title(&state), "Broken");
    }

    #[test]
    fn a_conflict_waits_for_all_answers() {
        let mut state = State::default();
        state.traffic.conflicts = vec!["a/x".into(), "b/y".into()];
        let (known, mut choice) = known(&state);
        assert_eq!(words_for(&known, &state, &choice).0, "2 files need you");
        choice.winners.insert("a/x".into(), Winner::Mine);
        assert_eq!(words_for(&known, &state, &choice).0, "One file needs you");
        assert!(hurdle(&state, &choice).is_some());
        choice.winners.insert("b/y".into(), Winner::Theirs);
        assert_eq!(words_for(&known, &state, &choice).0, "Every file has an answer");
        assert_eq!(hurdle(&state, &choice), None);
    }

    #[test]
    fn only_a_sync_can_always_be_tried() {
        let state = State::default();
        let blocked =
            [Direction::Get, Direction::Send, Direction::Both].map(|way| nothing(way, &state).is_some());
        assert_eq!(blocked, [true, true, false]);
    }

    #[test]
    fn the_last_result_stays_until_somebody_asks_again() {
        let mut state = State { asked: Some(100), ..State::default() };
        let (mut known, _) = known(&state);
        known.said = Some(("Got 1 change".into(), 100));
        assert!(answered(&known, &state).starts_with("Got 1 change, "));
        state.asked = Some(200);
        assert!(answered(&known, &state).starts_with("Server asked "));
        known.is_asking = true;
        assert_eq!(answered(&known, &state), "Asking the server");
        assert_eq!(answered(&Known::default(), &State::default()), "The server was never asked");
    }
}
