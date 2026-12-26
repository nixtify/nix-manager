//! Ends a program, as gently as it lets itself be ended: a question with its name first, then a moment to save its work,
//! and only then by force. Whoever wants that at once is asked just the same. Nothing ends that was not confirmed.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use super::{depends::Dependent, program::Subject};
use crate::{
    engine::{
        explain::Problem,
        performance::Moment,
        processes::Process,
        signals::{Held, Refusal},
    },
    ui::{widgets::background, words::count},
};

/// So long a program has time to save its work, before somebody is asked again.
const GENTLE: Duration = Duration::from_secs(3);
/// The next question comes later, because somebody wanted to wait.
const PATIENT: Duration = Duration::from_secs(15);
/// The kernel needs a moment to clean up.
const FORCED: Duration = Duration::from_secs(2);

/// How a program is to end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// It is asked to close, and can save its work.
    Gently,
    AtOnce,
}

/// How far the end of a program has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Somebody has to say yes, and has to know this first.
    Asked(How, Option<Dependent>),
    Closing,
    /// It did not close in time.
    Stuck,
}

/// One end, from the question to the last process.
struct Case {
    /// What it was in the list, by its key.
    key: String,
    /// "firefox"
    name: String,
    processes: Vec<Process>,
    stage: Stage,
    /// The processes that are held on to, once somebody has said yes.
    held: Option<Arc<Held>>,
}

/// What came out of it, in words, and whether that is bad.
pub type Outcome = (String, bool);

type Report = Rc<dyn Fn(Option<Outcome>)>;

/// The end that is going on, if there is one. Whoever asks for another one does not have to wait for it: the first
/// program goes on closing, and says when it is gone.
#[derive(Default)]
pub struct Endings {
    case: RefCell<Option<Case>>,
    /// Counts the questions, so that an answer finds the one that it belongs to.
    turn: Cell<u32>,
    /// Hears of everything that is different.
    report: RefCell<Option<Report>>,
}

/// What the window shows of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub key: String,
    pub title: String,
    pub detail: String,
    pub stage: Stage,
}

impl Endings {
    /// `report` runs after every step, and gets what there is to say at the end.
    pub fn when_changed(&self, report: impl Fn(Option<Outcome>) + 'static) {
        self.report.replace(Some(Rc::new(report)));
    }

    fn tell(&self, outcome: Option<Outcome>) {
        let report = self.report.borrow().clone();
        if let Some(report) = report {
            report(outcome);
        }
    }

    /// Asks whether this is to end.
    pub fn ask(&self, moment: &Moment, key: String, subject: Subject, how: How) {
        self.turn.set(self.turn.get() + 1);
        let processes = subject.processes();
        let depends = Dependent::of(moment, subject.group, processes);
        self.case.replace(Some(Case {
            key,
            name: subject.name().into(),
            processes: processes.to_vec(),
            stage: Stage::Asked(how, depends),
            held: None,
        }));
        self.tell(None);
    }

    /// What is on its way out.
    pub fn closing(&self) -> Option<String> {
        let case = self.case.borrow();
        case.as_ref().filter(|case| !matches!(case.stage, Stage::Asked(..))).map(|case| case.key.clone())
    }

    pub fn stage(&self) -> Option<Stage> {
        self.case.borrow().as_ref().map(|case| case.stage)
    }

    /// Says no to a question. Says whether there was one.
    pub fn keep(&self) -> bool {
        let is_asked = matches!(self.stage(), Some(Stage::Asked(..) | Stage::Stuck));
        if is_asked {
            self.case.take();
            self.tell(None);
        }
        is_asked
    }

    /// Says yes to the question.
    pub fn end(self: &Rc<Self>) {
        let (how, processes) = match &*self.case.borrow() {
            Some(Case { stage: Stage::Asked(how, _), processes, .. }) => (*how, processes.clone()),
            _ => return,
        };
        self.step(move || {
            let held = Held::of(&processes)?;
            let left = match how {
                How::Gently => {
                    held.ask()?;
                    held.wait(GENTLE)
                }
                How::AtOnce => {
                    held.force()?;
                    held.wait(FORCED)
                }
            };
            Ok((Arc::new(held), left))
        });
    }

    /// Gives a program that does not close more time.
    pub fn wait(self: &Rc<Self>) {
        self.go_on(|held| Ok(held.wait(PATIENT)));
    }

    /// Ends a program that does not close at once.
    pub fn force(self: &Rc<Self>) {
        self.go_on(|held| {
            held.force()?;
            Ok(held.wait(FORCED))
        });
    }

    fn go_on(self: &Rc<Self>, act: impl FnOnce(&Held) -> Result<usize, Refusal> + Send + 'static) {
        let held = match &*self.case.borrow() {
            Some(Case { stage: Stage::Stuck, held: Some(held), .. }) => Arc::clone(held),
            _ => return,
        };
        self.step(move || {
            let left = act(&held)?;
            Ok((held, left))
        });
    }

    /// Does something that takes a while, and looks at what is left after that.
    fn step(self: &Rc<Self>, act: impl FnOnce() -> Result<(Arc<Held>, usize), Refusal> + Send + 'static) {
        if let Some(case) = &mut *self.case.borrow_mut() {
            case.stage = Stage::Closing;
        }
        self.tell(None);
        let (endings, turn) = (Rc::clone(self), self.turn.get());
        let name = self.case.borrow().as_ref().map(|case| case.name.clone()).unwrap_or_default();
        background(
            move || Ok(act()?),
            move |result| {
                let is_current = endings.turn.get() == turn;
                let outcome = match result {
                    Ok((held, 1..)) if is_current => {
                        if let Some(case) = &mut *endings.case.borrow_mut() {
                            (case.stage, case.held) = (Stage::Stuck, Some(held));
                        }
                        None
                    }
                    Ok((_, 1..)) => Some((format!("{name} does not close"), false)),
                    Ok((_, 0)) => Some((format!("{name} has ended"), false)),
                    Err(error) => Some(match error.downcast_ref::<Refusal>() {
                        Some(Refusal::Gone) => (format!("{name} has ended"), false),
                        Some(refusal) => (format!("{name} still runs. {refusal}"), true),
                        None => (format!("{name} may still run. {}", Problem::of(&error).text()), true),
                    }),
                };
                if is_current && outcome.is_some() {
                    endings.case.take();
                }
                endings.tell(outcome);
            },
        );
    }

    /// What the bar says about it.
    pub fn shown(&self) -> Option<Shown> {
        let case = self.case.borrow();
        let Case { key, name, processes, stage, .. } = case.as_ref()?;
        let (title, detail) = match stage {
            Stage::Asked(how, depends) => {
                let rest = match how {
                    How::Gently => "What is not saved can get lost.",
                    How::AtOnce => "It ends at once. What is not saved is lost.",
                };
                let warning = depends.map(|depends| format!("{} ", depends.warning())).unwrap_or_default();
                (question(*how, name, processes.len()), format!("{warning}{rest}"))
            }
            Stage::Closing => (format!("{name} is closing"), "It has a moment to save its work.".into()),
            Stage::Stuck => {
                (format!("{name} does not close"), "Kill ends it at once. What is not saved is lost.".into())
            }
        };
        Some(Shown { key: key.clone(), title, detail, stage: *stage })
    }
}

fn question(how: How, name: &str, processes: usize) -> String {
    let verb = if how == How::Gently { "End" } else { "Kill" };
    match processes {
        1 => format!("{verb} {name}?"),
        all => format!("{verb} {name} and its {}?", count(all, "process")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{groups::Group, processes::Id};

    fn process(number: u32, parent: u32) -> Process {
        Process { id: Id { number, start: 1 }, parent, is_own: true, ..Process::default() }
    }

    fn group(name: &str, processes: Vec<Process>) -> Group {
        let (family, user) = (name.into(), "demo".into());
        Group { name: name.into(), family, user, is_own: true, processes, ..Group::default() }
    }

    #[test]
    fn questions_name_what_ends() {
        assert_eq!(question(How::Gently, "firefox", 14), "End firefox and its 14 processes?");
        assert_eq!(question(How::AtOnce, "fish", 1), "Kill fish?");
    }

    #[test]
    fn nothing_goes_on_without_a_question() {
        let endings = Rc::<Endings>::default();
        endings.end();
        endings.force();
        endings.wait();
        assert_eq!((endings.stage(), endings.keep(), endings.shown()), (None, false, None));
        let group = group("fish", vec![process(7, 1)]);
        endings.ask(&Moment::default(), "fish".into(), Subject { group: &group, process: None }, How::Gently);
        assert_eq!(endings.shown().unwrap().title, "End fish?");
        assert_eq!(endings.closing(), None);
        // Force is no answer to the first question.
        endings.force();
        assert_eq!(endings.stage(), Some(Stage::Asked(How::Gently, None)));
        assert!(endings.keep() && endings.stage().is_none());
        // A warning is still only a question.
        let session = self::group("systemd", vec![process(1, 0)]);
        endings.ask(
            &Moment::default(),
            "systemd".into(),
            Subject { group: &session, process: None },
            How::AtOnce,
        );
        assert_eq!(endings.stage(), Some(Stage::Asked(How::AtOnce, Some(Dependent::Session))));
        let shown = endings.shown().unwrap();
        assert_eq!((&*shown.title, endings.closing()), ("Kill systemd?", None));
        assert!(shown.detail.starts_with("Your whole session") && shown.detail.ends_with("is lost."));
    }
}
