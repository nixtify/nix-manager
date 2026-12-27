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
        index::Found,
        store::{self, Reason, split_name},
        weight::Weight,
    },
    util::Cancel,
    view::subject::{Standing, Subject},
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

    pub fn problem(&self) -> Option<&Problem> {
        match self {
            Self::Failed(problem) => Some(problem),
            _ => None,
        }
    }

    fn of(answer: Option<anyhow::Result<T>>) -> Self {
        match answer {
            Some(Ok(answer)) => Self::Known(answer),
            Some(Err(error)) => Self::Failed(Problem::of(&error)),
            None => Self::Nothing,
        }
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

/// What to find out about.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Question {
    /// Nothing for something that is not in the index.
    pub package: Option<Package>,
    pub here: Option<Here>,
}

impl Question {
    pub fn about(subject: &Subject, channel: &str) -> Self {
        let entry = subject.found.as_ref().map(Found::entry);
        let package = entry.as_ref().map(|entry| Package {
            channel: channel.into(),
            attribute: entry.attribute.into(),
            is_free: entry.is_free,
        });
        let here = match (&subject.standing, entry) {
            (Standing::Mine { entry, .. }, _) => {
                entry.paths.first().map(|path| Here { root: path.clone(), name: split_name(path).0.into() })
            }
            (_, Some(entry)) if subject.version.is_some() => {
                Some(Here { root: generations::RUNNING.into(), name: entry.name.into() })
            }
            _ => None,
        };
        Self { package, here }
    }
}

/// A package of the index.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Package {
    pub channel: String,
    pub attribute: String,
    pub is_free: bool,
}

/// Something that is installed: a path that needs it, and how the store calls it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Here {
    pub root: String,
    pub name: String,
}

/// An answer, and in which round it was given.
#[derive(Default)]
struct Part<T> {
    answer: Answer<T>,
    round: Option<u32>,
}

#[derive(Default)]
struct Known {
    details: Part<Details>,
    weight: Part<Weight>,
    reason: Part<Reason>,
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
        if *self.question.borrow() != question {
            self.stop();
            self.question.replace(question.clone());
            if let Some(question) = &question {
                self.ask(question);
            }
        }
        let answers = self.answers.borrow();
        let known = question.and_then(|question| answers.get(&question));
        known
            .map(|known| Facts {
                details: known.details.answer.clone(),
                weight: known.weight.answer.clone(),
                reason: known.reason.answer.clone(),
            })
            .unwrap_or_default()
    }

    /// Asks for everything that nobody has asked for in this round.
    fn ask(self: &Rc<Self>, question: &Question) {
        let round = Some(self.round.get());
        let rounds = self
            .answers
            .borrow()
            .get(question)
            .map_or([None; 3], |known| [known.details.round, known.weight.round, known.reason.round]);
        let [has_details, has_weight, has_reason] = rounds.map(|known| known == round);
        if !has_details {
            self.read(question.clone());
        }
        match &question.here {
            Some(_) if !has_reason => self.after(PAUSE, question.clone(), Self::look),
            None if !has_weight => self.after(LONG_PAUSE, question.clone(), Self::weigh),
            _ => {}
        }
    }

    /// Asks for the size again, because that did not work.
    pub fn retry(self: &Rc<Self>) {
        let question = self.question.borrow().clone();
        if let Some(question) = question {
            let nothing = || (Part::default(), Part::default());
            self.answer(&question, |known| (known.weight, known.reason) = nothing());
            self.ask(&question);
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

    /// What is on the disk. That is there before anybody sees that it was missing.
    fn read(self: &Rc<Self>, question: Question) {
        let (own, place) = (Rc::clone(self), self.app.data.borrow().place.clone());
        let (package, round) = (question.package.clone(), Some(self.round.get()));
        background(
            move || {
                let Some(package) = package else { return Ok((None, None)) };
                let weight = place.and_then(|place| Weight::recall(&place, &package.attribute));
                Ok((Details::read(&package.channel, &package.attribute), weight))
            },
            move |known| {
                let (details, weight) = match known {
                    Ok((details, weight)) => (details.map_or(Answer::Nothing, Answer::Known), weight),
                    Err(error) => (Answer::Failed(Problem::of(&error)), None),
                };
                own.answer(&question, |known| {
                    known.details = Part { answer: details, round };
                    if let (Some(weight), Answer::Asking) = (weight, &known.weight.answer) {
                        known.weight.answer = Answer::Known(weight);
                    }
                });
            },
        );
    }

    /// The store knows how large something is and what needs it.
    fn look(self: &Rc<Self>, question: Question) {
        let Some(here) = question.here.clone() else { return };
        let (own, round) = (Rc::clone(self), Some(self.round.get()));
        background(
            move || store::reason(&here.root, &here.name),
            move |reason| {
                let answer = Answer::of(reason.transpose());
                own.answer(&question, |known| known.reason = Part { answer, round });
            },
        );
    }

    /// Nix knows the rest, but takes a moment. While a job runs it has other things to do.
    fn weigh(self: &Rc<Self>, question: Question) {
        let Some(package) = question.package.clone() else { return };
        let place = self.app.data.borrow().place.clone();
        let Some(place) = place.filter(|_| !self.app.is_working()) else {
            self.answer(&question, |known| {
                if known.weight.answer == Answer::Asking {
                    known.weight.answer = Answer::Nothing;
                }
            });
            return;
        };
        let cancel = Cancel::default();
        self.cancel.replace(cancel.clone());
        let (own, round, stops) = (Rc::clone(self), Some(self.round.get()), cancel.clone());
        background(
            move || Weight::ask(&place, &package.attribute, package.is_free, &stops),
            move |weight| {
                // Whoever comes back later gets another try.
                if !cancel.is_cancelled() {
                    let answer = Answer::of(Some(weight));
                    own.answer(&question, |known| known.weight = Part { answer, round });
                }
            },
        );
    }
}
