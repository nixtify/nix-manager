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
    known::Login,
};
use crate::{
    engine::{
        dots::{Caution, Direction, Done, Exchange, Need, Order, State, Traffic},
        explain::Problem,
        history::{Subject, Task},
        live::Live,
        login::{self, GitHub},
    },
    paths::display,
};

/// How many titles of commits a question shows.
const TITLES: usize = 8;

impl App {
    /// Runs an order in place: the page stays, and shows how everything stands after it.
    pub(in crate::ui) fn obey(self: &Rc<Self>, order: Order) {
        let Some(dots) = self.dots.borrow().place.clone() else { return };
        let (title, task) = (order.title(), Task::Dots(order.clone()));
        let is_sync = matches!(order, Order::Sync(_));
        self.dots.borrow_mut().said = None;
        self.start(
            Subject::new(title, task),
            order.steps(),
            false,
            move |live, cancel| {
                let served = match order.run(&dots, live, cancel) {
                    Ok(done) => Served { done, need: None },
                    Err(error) => match Need::of(&error) {
                        // The page can get what is missing, so this is no failure.
                        Some(need) => missing(&error, need, live),
                        None => return Err(error),
                    },
                };
                Ok((served, dots.state()))
            },
            move |app, (served, state)| app.served(served, state, is_sync),
        );
    }

    fn served(self: &Rc<Self>, Served { done, need }: Served, state: State, is_sync: bool) -> Notice {
        let copies = done.copies.as_deref().map(display);
        let mut text = done.text;
        if need == Some(Need::Login) {
            self.ask_dots();
        } else if is_sync {
            let mut known = self.dots.borrow_mut();
            // The server has just answered.
            known.refusal = None;
            known.said = Some(text.clone());
        } else if let Some(copies) = &copies {
            text += &format!(". What was there before is in {copies}");
        }
        {
            let choice = &mut self.choices.borrow_mut().dots;
            choice.version = None;
            if need.is_none() {
                choice.winners.clear();
            }
        }
        self.put_dots(state);
        if let Some(copies) = copies.filter(|_| is_sync) {
            self.tell(format!("Both versions of what was changed twice are in {copies}"), false);
        }
        Notice { text, bad: done.is_bad }
    }

    /// Brings both sides together, or only one of them. Commits that have nothing to do with the dots only go along if
    /// somebody has seen them.
    pub(super) fn sync_dots(self: &Rc<Self>, direction: Direction) {
        let known = self.dots.borrow();
        let Some(state) = known.state.clone() else { return };
        drop(known);
        let winners = &self.choices.borrow().dots.winners;
        let winners = winners.iter().map(|(file, winner)| (file.clone().into_os_string(), *winner)).collect();
        let direction = useful(direction, &state.traffic);
        let exchange = Exchange { direction, winners, agreed: Vec::new() };
        let foreign: Vec<_> = state.traffic.foreign().map(|entry| entry.commit.clone()).collect();
        if direction == Direction::Get || foreign.is_empty() {
            self.obey(Order::Sync(exchange));
            return;
        }
        let titles: Vec<String> = foreign.iter().map(|commit| commit.title.clone()).collect();
        let agreed = foreign.into_iter().map(|commit| commit.id).collect();
        self.ask_for_foreign(&titles, Exchange { agreed, ..exchange });
    }

    fn ask_for_foreign(self: &Rc<Self>, titles: &[String], exchange: Exchange) {
        let title = match titles.len() {
            1 => "One commit has nothing to do with the dots".to_string(),
            count => format!("{count} commits have nothing to do with the dots"),
        };
        let sheet = sheet(&title);
        let text =
            "They are in the same repository and were never sent, so they go along or everything waits.";
        sheet.append(&paragraph(text, &["dim"]));
        let list = column(4.0);
        for title in titles.iter().take(TITLES) {
            let row = label(title, &["mono"]);
            row.set_tooltip_text(Some(title));
            list.append(&row);
        }
        if titles.len() > TITLES {
            list.append(&label(&format!("and {} more", titles.len() - TITLES), &["caption"]));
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

/// What came of an order, and what is missing for more.
struct Served {
    done: Done,
    need: Option<Need>,
}

fn missing(error: &anyhow::Error, need: Need, live: &Live) -> Served {
    let text = Problem::of(error).title;
    live.result(text.clone());
    Served { done: Done { text, is_bad: true, copies: None }, need: Some(need) }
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
    use crate::engine::dots::Entry;

    #[test]
    fn nobody_is_asked_without_a_reason() {
        let entry = |file: &str| Entry { files: vec![PathBuf::from(file)], ..Entry::default() };
        let mut traffic = Traffic { outgoing: vec![entry("config/a/x")], ..Traffic::default() };
        assert_eq!(useful(Direction::Both, &traffic), Direction::Both);
        traffic.outgoing.push(entry("flake.nix"));
        assert_eq!(useful(Direction::Both, &traffic), Direction::Get);
        assert_eq!(useful(Direction::Send, &traffic), Direction::Send);
    }
}
