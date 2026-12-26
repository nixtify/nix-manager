//! What somebody can ask for on the page. Everything that changes something is a job, and everything that nobody should do
//! by accident is asked about first.

use std::{ffi::OsString, rc::Rc};

use gtk::{glib, prelude::*};

use super::{
    super::{
        App,
        messages::Notice,
        page::What,
        sheets::{answers, ask, confirm, sheet},
        widgets::{column, label, paragraph},
    },
    known::{Login, Refusal},
};
use crate::{
    engine::{
        check::now,
        dots::{Caution, Direction, Done, Entry, Exchange, Need, Order, State, Traffic},
        explain::Problem,
        history::{Subject, Task},
        login::{self, GitHub},
    },
    paths::display,
};

/// How many titles of commits a question shows.
const TITLES: usize = 8;
/// How many of the files of each.
const FILES: usize = 3;

impl App {
    /// Runs an order in place: the page stays, and shows how everything stands after it.
    pub(in crate::ui) fn obey(self: &Rc<Self>, order: Order) {
        let Some(dots) = self.dots.borrow().place.clone() else { return };
        let (title, task) = (order.title(), Task::Dots(order.clone()));
        let direction = match &order {
            Order::Sync(exchange) => Some(exchange.direction),
            _ => None,
        };
        self.dots.borrow_mut().said = None;
        self.start(
            Subject::new(title, task),
            order.steps(),
            false,
            move |live, cancel| {
                let end = match order.run(&dots, live, cancel) {
                    Ok(done) => End::Done(done),
                    Err(error) => match Need::of(&error) {
                        // The page can get what is missing, so this is no failure.
                        Some(need) => End::Missing(need, Problem::of(&error)),
                        None => return Err(error),
                    },
                };
                if let End::Missing(_, problem) = &end {
                    live.result(problem.title.clone());
                }
                Ok((end, dots.state()))
            },
            move |app, (end, state)| app.obeyed(end, state, direction),
        );
    }

    /// Shows how everything stands after an order. It had a direction if it was a sync.
    fn obeyed(self: &Rc<Self>, end: End, state: State, direction: Option<Direction>) -> Notice {
        let needs_yes = matches!(end, End::Missing(Need::Answer, _)) && is_for_foreign(&state.traffic);
        let notice = match end {
            End::Done(done) => self.done(done, direction.is_some()),
            End::Missing(need, problem) => {
                let text = problem.title.clone();
                let needs_login = need == Need::Login;
                self.dots.borrow_mut().refusal = needs_login.then_some(Refusal { problem, needs_login });
                Notice { text, bad: true }
            }
        };
        self.put_dots(state);
        // The switch and the server can have something new to say as well.
        self.read_dots();
        if let Some(direction) = direction.filter(|_| needs_yes) {
            // Somebody has made a commit since the page has looked, so nobody was asked about it.
            self.sync_dots(direction);
        }
        notice
    }

    fn done(self: &Rc<Self>, done: Done, is_sync: bool) -> Notice {
        let copies = done.copies.as_deref().map(display);
        let mut text = done.text;
        {
            let choice = &mut self.choices.borrow_mut().dots;
            choice.version = None;
            choice.winners.clear();
        }
        if is_sync {
            let mut known = self.dots.borrow_mut();
            // The server has just answered.
            (known.refusal, known.said) = (None, Some((text.clone(), now())));
        }
        match copies {
            Some(copies) if is_sync => {
                self.tell(
                    format!("Both versions of what was changed on both sides are in “{copies}”"),
                    false,
                );
            }
            Some(copies) => text += &format!(". What was there before is in “{copies}”"),
            None => {}
        }
        Notice { text, bad: done.is_bad }
    }

    /// Brings both sides together, or only one of them. Commits that have nothing to do with the dots only go along if
    /// somebody has seen them.
    pub(super) fn sync_dots(self: &Rc<Self>, direction: Direction) {
        let Some(state) = self.dots.borrow().state.clone() else { return };
        let winners = &self.choices.borrow().dots.winners;
        let winners = winners.iter().map(|(file, winner)| (file.clone().into_os_string(), *winner)).collect();
        let direction = useful(direction, &state.traffic);
        let exchange = Exchange { direction, winners, agreed: Vec::new() };
        let foreign: Vec<&Entry> = state.traffic.foreign().collect();
        if direction == Direction::Get || foreign.is_empty() {
            self.obey(Order::Sync(exchange));
            return;
        }
        let agreed = foreign.iter().map(|entry| entry.commit.id.clone()).collect();
        self.ask_for_foreign(&foreign, Exchange { agreed, ..exchange });
    }

    fn ask_for_foreign(self: &Rc<Self>, foreign: &[&Entry], exchange: Exchange) {
        let title = match foreign.len() {
            1 => "One commit has files that do not belong to the dots".to_string(),
            count => format!("{count} commits have files that do not belong to the dots"),
        };
        let sheet = sheet(&title);
        let text =
            "They are in the same repository and were never sent, so they go along or everything waits.";
        sheet.append(&paragraph(text, &["dim"]));
        let list = column(4.0);
        for entry in foreign.iter().take(TITLES) {
            for (text, class) in [(entry.commit.title.clone(), "mono"), (files(entry), "caption")] {
                let row = label(&text, &[class]);
                row.set_tooltip_text(Some(&text));
                list.append(&row);
            }
        }
        if foreign.len() > TITLES {
            list.append(&label(&format!("and {} more", foreign.len() - TITLES), &["caption"]));
        }
        sheet.append(&list);
        let app = Rc::clone(self);
        answers(self, &sheet, "Not now", ("Send them too", "primary"), move || {
            app.obey(Order::Sync(exchange.clone()));
        });
        self.open_sheet(&sheet, 460.0);
    }

    /// Takes a folder into the repository. Whatever speaks against that has to be read first.
    pub(super) fn take_in(self: &Rc<Self>, name: OsString, cautions: &[Caution], replaces: bool) {
        let shown = name.display().to_string();
        let order = Order::Adopt { name, in_spite: !cautions.is_empty() };
        if cautions.is_empty() && !replaces {
            self.obey(order);
            return;
        }
        let reasons: Vec<String> = cautions.iter().map(Caution::text).collect();
        let obeying = Rc::clone(self);
        let obey = move || obeying.obey(order.clone());
        if cautions.iter().any(Caution::is_secret) {
            let warning = "Whoever can read the repository can read this too, and it stays in its earlier versions for \
                           good.";
            let text = format!("{}.\n\n{warning}", reasons.join(".\n"));
            confirm(self, &format!("Share what is in {shown}?"), &text, "Take in all the same", obey);
            return;
        }
        let replaced = "The folder in the repository is replaced by the one of this computer, for all of them. The old \
                        one is kept as a copy.";
        let reasons = if reasons.is_empty() { String::new() } else { format!("{}.", reasons.join(".\n")) };
        let text = [reasons.as_str(), if replaces { replaced } else { "" }];
        let text = text.into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n\n");
        ask(self, &format!("Take in {shown}?"), &text, "Take in", obey);
    }

    pub(super) fn leave_out(self: &Rc<Self>, name: OsString) {
        let title = format!("Leave {} out?", name.display());
        let text = "This computer gets a folder of its own with the same files. The other computers keep what they have.";
        let app = Rc::clone(self);
        ask(self, &title, text, "Leave out", move || app.obey(Order::Release { name: name.clone() }));
    }

    /// Signs in to GitHub. The page shows what has to be entered there.
    pub(in crate::ui) fn sign_in(self: &Rc<Self>) {
        if self.is_working() {
            return;
        }
        let Some(dots) = self.dots.borrow().place.clone() else { return };
        self.dots.borrow_mut().invitation = None;
        let (sender, receiver) = async_channel::bounded(1);
        let app = Rc::clone(self);
        glib::spawn_future_local(async move {
            if let Ok(invitation) = receiver.recv().await {
                app.dots.borrow_mut().invitation = Some(invitation);
                app.dots_changed(What::JOB);
            }
        });
        self.start(
            Subject::new("Signing in to GitHub", Task::SignIn),
            &login::STEPS,
            false,
            move |live, cancel| {
                GitHub::default().sign_in_for(&dots.repo, live, cancel, |invitation| {
                    let _ = sender.send_blocking(invitation);
                })
            },
            |app, account| {
                {
                    let mut known = app.dots.borrow_mut();
                    known.refusal = None;
                    known.login = Login { account: Some(account.clone()), is_private: None };
                }
                app.ask_dots();
                format!("Signed in as {account}").into()
            },
        );
    }
}

/// How an order ended, if it did not fail.
enum End {
    Done(Done),
    /// It can only go on once somebody has done something.
    Missing(Need, Problem),
}

/// The files of a commit that do not belong to the dots, as many as somebody can read in a line.
fn files(entry: &Entry) -> String {
    let mut names = entry.foreign_files().map(|file| file.display().to_string());
    let shown: Vec<String> = names.by_ref().take(FILES).collect();
    match names.count() {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

/// Whether an answer that is missing is the yes to commits that somebody can see now. Without any of them there is nothing
/// to ask, and the same sync would only start again and again.
fn is_for_foreign(traffic: &Traffic) -> bool {
    traffic.conflicts.is_empty() && traffic.foreign().next().is_some()
}

/// Without anything of the dots to send, nobody has to be asked about the rest.
fn useful(direction: Direction, traffic: &Traffic) -> Direction {
    let has_foreign = traffic.foreign().next().is_some();
    let is_idle = direction == Direction::Both && traffic.unsent.is_empty();
    if is_idle && has_foreign { Direction::Get } else { direction }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn entry(file: &str) -> Entry {
        Entry { files: vec![PathBuf::from(file)], ..Entry::default() }
    }

    #[test]
    fn a_sync_starts_again_only_with_a_question() {
        let mut traffic = Traffic { outgoing: vec![entry("config/a/x")], ..Traffic::default() };
        assert!(!is_for_foreign(&traffic));
        traffic.outgoing.push(entry("flake.nix"));
        assert!(is_for_foreign(&traffic));
        traffic.conflicts.push("a/x".into());
        assert!(!is_for_foreign(&traffic));
    }

    #[test]
    fn a_question_names_what_goes_along() {
        let mut one = entry("config/a/x");
        one.files.extend(["flake.nix", "one.nix"].map(PathBuf::from));
        assert_eq!(files(&one), "flake.nix, one.nix");
        one.files.extend(["two.nix", "three.nix"].map(PathBuf::from));
        assert_eq!(files(&one), "flake.nix, one.nix, two.nix and 1 more");
    }

    #[test]
    fn nobody_is_asked_without_a_reason() {
        let mut traffic = Traffic { outgoing: vec![entry("config/a/x")], ..Traffic::default() };
        assert_eq!(useful(Direction::Both, &traffic), Direction::Both);
        traffic.outgoing.push(entry("flake.nix"));
        assert_eq!(useful(Direction::Both, &traffic), Direction::Get);
        assert_eq!(useful(Direction::Send, &traffic), Direction::Send);
    }
}
