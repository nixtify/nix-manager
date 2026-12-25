//! What there is to know about the chosen program. The index answers at once, everything here is found out in the
//! background and kept.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Duration,
};

use gtk::glib;

use super::super::{
    App,
    page::{Page, What},
    widgets::background,
};
use crate::{
    engine::{
        details::Details,
        explain::Problem,
        generations,
        store::{self, Reason},
        weight::Weight,
    },
    util::Cancel,
};

/// Somebody who goes through the list with the keyboard is not asked about.
const PAUSE: Duration = Duration::from_millis(60);
/// Asking Nix takes the whole computer for a moment, so only for what somebody stays at.
const LONG_PAUSE: Duration = Duration::from_millis(500);

/// An answer that is not there at once.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Answer<T> {
    #[default]
    Asking,
    Known(T),
    /// Nobody knows it.
    Nothing,
    Failed(Problem),
}

impl<T> Answer<T> {
    pub fn known(&self) -> Option<&T> {
        match self {
            Self::Known(answer) => Some(answer),
            _ => None,
        }
    }
}

impl<T> Answer<T> {
    fn of(answer: Option<anyhow::Result<T>>) -> Self {
        match answer {
            Some(Ok(answer)) => Self::Known(answer),
            Some(Err(error)) => Self::Failed(Problem::of(&error)),
            None => Self::Nothing,
        }
    }
}

impl<T> From<Option<T>> for Answer<T> {
    fn from(answer: Option<T>) -> Self {
        answer.map_or(Self::Nothing, Self::Known)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub details: Answer<Details>,
    /// What comes with it, for something that is not there yet.
    pub weight: Answer<Weight>,
    /// Why it is here and what goes with it, for something that is.
    pub reason: Answer<Reason>,
}

/// A package of the index.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Question {
    pub channel: String,
    pub attribute: String,
    /// How the store calls it.
    pub name: String,
    pub is_free: bool,
    pub is_installed: bool,
}

/// What is known about a package, and when each part of it was asked for.
#[derive(Default)]
struct Known {
    facts: Facts,
    read: Option<u32>,
    weighed: Option<u32>,
}

pub struct Asking {
    app: Rc<App>,
    answers: RefCell<HashMap<Question, Known>>,
    question: RefCell<Option<Question>>,
    /// Grows with every look at the system. Older answers are shown until there are new ones.
    round: Cell<u32>,
    /// Grows with every question, so that nobody asks for something that is gone.
    turn: Cell<u32>,
    cancel: RefCell<Cancel>,
}

impl Asking {
    pub fn new(app: &Rc<App>) -> Rc<Self> {
        Rc::new(Self {
            app: Rc::clone(app),
            answers: RefCell::default(),
            question: RefCell::default(),
            round: Cell::default(),
            turn: Cell::default(),
            cancel: RefCell::default(),
        })
    }

    /// The system or its sources can be others now.
    pub fn look_again(&self) {
        self.round.set(self.round.get().wrapping_add(1));
        self.question.take();
    }

    /// Stops what is only good for somebody who looks at it.
    pub fn stop(&self) {
        self.turn.set(self.turn.get().wrapping_add(1));
        self.cancel.take().cancel();
        self.question.take();
    }

    /// What is known by now. Everything else follows, and `App::changed_on` says so.
    pub fn about(self: &Rc<Self>, question: Option<Question>) -> Facts {
        let is_other = *self.question.borrow() != question;
        if is_other {
            self.stop();
            self.question.replace(question.clone());
        }
        let Some(question) = question else { return Facts::default() };
        let answers = self.answers.borrow();
        let known = answers.get(&question);
        if is_other {
            let round = Some(self.round.get());
            if known.is_none_or(|known| known.read != round) {
                self.after(PAUSE, question.clone(), Self::read);
            }
            if !question.is_installed && known.is_none_or(|known| known.weighed != round) {
                self.after(LONG_PAUSE, question.clone(), Self::weigh);
            }
        }
        known.map(|known| known.facts.clone()).unwrap_or_default()
    }

    /// Asks for the weight again, because that did not work.
    pub fn retry(self: &Rc<Self>) {
        let question = self.question.borrow().clone();
        if let Some(question) = question {
            self.answer(&question, |known| known.facts.weight = Answer::Asking);
            self.weigh(question);
        }
    }

    fn after(self: &Rc<Self>, pause: Duration, question: Question, ask: fn(&Rc<Self>, Question)) {
        let (own, turn) = (Rc::clone(self), self.turn.get());
        glib::timeout_add_local_once(pause, move || {
            if own.turn.get() == turn {
                ask(&own, question);
            }
        });
    }

    fn answer(&self, question: &Question, write: impl FnOnce(&mut Known)) {
        write(self.answers.borrow_mut().entry(question.clone()).or_default());
        self.app.changed_on(&[Page::Programs], What::PREVIEW);
    }

    /// Everything that is on the disk.
    fn read(self: &Rc<Self>, question: Question) {
        let (own, place) = (Rc::clone(self), self.app.data.borrow().place.clone());
        let (asked, round) = (question.clone(), self.round.get());
        background(
            move || {
                let details = Details::read(&asked.channel, &asked.attribute);
                let look = || store::reason(generations::RUNNING, &asked.name).transpose();
                let reason = asked.is_installed.then(look).flatten();
                let weight = place.and_then(|place| Weight::recall(&place, &asked.attribute));
                Ok((details, reason, weight))
            },
            move |known| {
                let (details, reason, weight) = match known {
                    Ok((details, reason, weight)) => (details.into(), Answer::of(reason), weight),
                    Err(error) => {
                        let problem = Problem::of(&error);
                        (Answer::Failed(problem.clone()), Answer::Failed(problem), None)
                    }
                };
                own.answer(&question, |known| {
                    (known.facts.details, known.facts.reason, known.read) = (details, reason, Some(round));
                    if let (Some(weight), Answer::Asking) = (weight, &known.facts.weight) {
                        known.facts.weight = Answer::Known(weight);
                    }
                });
            },
        );
    }

    /// Nix knows the rest, but takes a moment. While a job runs it has other things to do.
    fn weigh(self: &Rc<Self>, question: Question) {
        let place = self.app.data.borrow().place.clone();
        let Some(place) = place.filter(|_| !self.app.is_working()) else {
            self.answer(&question, |known| {
                if known.facts.weight == Answer::Asking {
                    known.facts.weight = Answer::Nothing;
                }
            });
            return;
        };
        let cancel = Cancel::default();
        self.cancel.replace(cancel.clone());
        let (own, asked, stops) = (Rc::clone(self), question.clone(), cancel.clone());
        let round = self.round.get();
        background(
            move || Weight::ask(&place, &asked.attribute, asked.is_free, &stops),
            move |weight| {
                // Whoever comes back later gets another try.
                if !cancel.is_cancelled() {
                    own.answer(&question, |known| {
                        (known.facts.weight, known.weighed) = (Answer::of(Some(weight)), Some(round));
                    });
                }
            },
        );
    }
}
