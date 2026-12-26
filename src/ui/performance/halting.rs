//! Lets a program stand still for a while, and go on after that. Nothing gets lost by that, so nobody is asked first.

use std::rc::Rc;

use super::{
    Performance,
    depends::{Dependent, obstacle},
};
use crate::{
    engine::signals::{Held, Refusal},
    ui::{bar::Action, widgets::background},
};

impl Performance {
    /// The button for it, and why it cannot be used if that is so.
    pub(super) fn halting(&self) -> Option<Action> {
        let choice = self.choice();
        let (is_halted, need) = self.with_subject(&choice, |subject| {
            let is_halted = subject.is_halted();
            let record = self.feed().record.borrow();
            let moment = record.moment.as_ref().filter(|_| !is_halted);
            let depends = moment.and_then(|moment| Dependent::of(moment, subject.group, subject.processes()));
            (is_halted, obstacle(&subject).or(depends.and_then(Dependent::need).map(String::from)))
        })?;
        let run = self.run(Self::turn_halt);
        let action = if is_halted {
            Action::new("play", "Resume", run).hint("Let it go on (S)")
        } else {
            Action::new("pause", "Suspend", run).hint("Let it stand still until you resume it (S)")
        };
        // While the numbers stand still, nobody could see what it does.
        let need = need.or(self.feed().is_held().then(|| "The view is paused".into()));
        Some(match need {
            Some(need) => action.hint(need).ready(false),
            None => action,
        })
    }

    pub(super) fn turn_halt(&self) {
        if !self.halting().is_some_and(|action| action.is_ready()) {
            return;
        }
        let chosen = self.with_subject(&self.choice(), |subject| {
            (subject.name().to_string(), subject.processes().to_vec(), subject.is_halted())
        });
        let Some((name, processes, is_halted)) = chosen else { return };
        let app = Rc::clone(&self.app);
        background(
            move || {
                let held = Held::of(&processes)?;
                Ok(if is_halted { held.go_on() } else { held.halt() }?)
            },
            move |result| {
                app.performance.look_again();
                match result {
                    Ok(()) if is_halted => app.tell(format!("{name} goes on"), false),
                    Ok(()) => app.tell(format!("{name} stands still. It keeps its memory"), false),
                    Err(error) => match error.downcast_ref::<Refusal>() {
                        Some(Refusal::Gone) => app.tell(format!("{name} has ended"), false),
                        _ => app.tell(format!("{name} is as before. {error}"), true),
                    },
                }
            },
        );
    }
}
