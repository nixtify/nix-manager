//! Ends a program, as gently as it lets itself be ended: a question with its name first, then a moment to save its work,
//! and only then by force. Nothing ends that was not confirmed like this.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use super::program::Subject;
use crate::{
    engine::{
        ending::{Ending, Refusal},
        explain::Problem,
        groups::Group,
        performance::Moment,
        processes::Process,
    },
    ui::{widgets::background, words::count},
};

/// So long a program has time to save its work, before somebody is asked again.
const GENTLE: Duration = Duration::from_secs(3);
/// The next question comes later, because somebody wanted to wait.
const PATIENT: Duration = Duration::from_secs(15);
/// The kernel needs a moment to clean up.
const FORCED: Duration = Duration::from_secs(2);

/// How far the end of a program has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Somebody has to say yes, and has to know this first.
    Asked(Option<&'static str>),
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
    ending: Option<Arc<Ending>>,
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
    pub fn ask(&self, moment: &Moment, key: String, subject: Subject) {
        self.turn.set(self.turn.get() + 1);
        let processes = subject.process.map_or(&*subject.group.processes, std::slice::from_ref);
        let warning = warning(subject.group, processes, &above(moment, std::process::id()));
        self.case.replace(Some(Case {
            key,
            name: subject.name().into(),
            processes: processes.to_vec(),
            stage: Stage::Asked(warning),
            ending: None,
        }));
        self.tell(None);
    }

    /// What is on its way out.
    pub fn closing(&self) -> Option<String> {
        let case = self.case.borrow();
        case.as_ref().filter(|case| !matches!(case.stage, Stage::Asked(_))).map(|case| case.key.clone())
    }

    pub fn stage(&self) -> Option<Stage> {
        self.case.borrow().as_ref().map(|case| case.stage)
    }

    /// Says no to a question. Says whether there was one.
    pub fn keep(&self) -> bool {
        let is_asked = matches!(self.stage(), Some(Stage::Asked(_) | Stage::Stuck));
        if is_asked {
            self.case.take();
            self.tell(None);
        }
        is_asked
    }

    /// Says yes to the question.
    pub fn end(self: &Rc<Self>) {
        let processes = match &*self.case.borrow() {
            Some(Case { stage: Stage::Asked(_), processes, .. }) => processes.clone(),
            _ => return,
        };
        self.step(move || {
            let ending = Ending::of(&processes)?;
            ending.ask()?;
            let left = ending.wait(GENTLE);
            Ok((Arc::new(ending), left))
        });
    }

    /// Gives a program that does not close more time.
    pub fn wait(self: &Rc<Self>) {
        self.go_on(|ending| Ok(ending.wait(PATIENT)));
    }

    /// Ends a program that does not close at once.
    pub fn force(self: &Rc<Self>) {
        self.go_on(|ending| {
            ending.force()?;
            Ok(ending.wait(FORCED))
        });
    }

    fn go_on(self: &Rc<Self>, act: impl FnOnce(&Ending) -> Result<usize, Refusal> + Send + 'static) {
        let ending = match &*self.case.borrow() {
            Some(Case { stage: Stage::Stuck, ending: Some(ending), .. }) => Arc::clone(ending),
            _ => return,
        };
        self.step(move || {
            let left = act(&ending)?;
            Ok((ending, left))
        });
    }

    /// Does something that takes a while, and looks at what is left after that.
    fn step(self: &Rc<Self>, act: impl FnOnce() -> Result<(Arc<Ending>, usize), Refusal> + Send + 'static) {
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
                    Ok((ending, 1..)) if is_current => {
                        if let Some(case) = &mut *endings.case.borrow_mut() {
                            (case.stage, case.ending) = (Stage::Stuck, Some(ending));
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
            Stage::Asked(warning) => {
                let rest = "What is not saved can get lost.";
                let detail = warning.map_or(rest.into(), |warning| format!("{warning} {rest}"));
                (question(name, processes.len()), detail)
            }
            Stage::Closing => (format!("{name} is closing"), "It has a moment to save its work.".into()),
            Stage::Stuck => {
                (format!("{name} does not close"), "Force ends it at once. What is not saved is lost.".into())
            }
        };
        Some(Shown { key: key.clone(), title, detail, stage: *stage })
    }
}

fn question(name: &str, processes: usize) -> String {
    match processes {
        1 => format!("End {name}?"),
        all => format!("End {name} and its {}?", count(all, "process")),
    }
}

/// A process and everything that it was started by, up to the first one.
fn above(moment: &Moment, number: u32) -> Vec<u32> {
    let all = || moment.groups.iter().flat_map(|group| &group.processes);
    let parent = |number: &u32| all().find(|one| one.id.number == *number).map(|one| one.parent);
    // Not without an end, because the parents can be from a moment ago.
    std::iter::successors(Some(number), parent).take_while(|number| *number > 1).take(64).collect()
}

/// Programs that a desktop consists of. Without them, more than their own window is gone.
const DESKTOPS: [&str; 17] = [
    "niri",
    "hyprland",
    "sway",
    "river",
    "labwc",
    "wayfire",
    "weston",
    "mangowc",
    "gnome-shell",
    "kwin_wayland",
    "kwin_x11",
    "cosmic-comp",
    "xorg",
    "x",
    "i3",
    "bspwm",
    "xwayland",
];
const SESSIONS: [&str; 8] = [
    "systemd",
    "dbus-broker",
    "dbus-daemon",
    "dbus-broker-launch",
    "login",
    "greetd",
    "gdm-session-worker",
    "sddm-helper",
];
const SHELLS: [&str; 7] = ["noctalia", "noctalia-shell", "quickshell", "waybar", "ags", "eww", "plasmashell"];

/// What else is gone when this ends, if that is more than the program itself. `above` begins with this program here.
fn warning(group: &Group, processes: &[Process], above: &[u32]) -> Option<&'static str> {
    let names = [&*group.name, &*group.family];
    let is_one_of =
        |list: &[&str]| names.iter().any(|name| list.iter().any(|one| one.eq_ignore_ascii_case(name)));
    let has = |number: &u32| processes.iter().any(|process| process.id.number == *number);
    if above.first().is_some_and(has) {
        Some("That is this window. It closes with it.")
    } else if is_one_of(&SESSIONS) {
        Some("Your whole session depends on it, and closes with it.")
    } else if is_one_of(&DESKTOPS) {
        Some("Your desktop runs in it. All windows close with it.")
    } else if is_one_of(&SHELLS) {
        Some("It is a part of your desktop. You may have to log in again to get it back.")
    } else if above.iter().any(has) {
        Some("Nix Manager was started by it, and can close with it.")
    } else {
        None
    }
}

/// Why this cannot end, in a sentence, or nothing if it can.
pub fn obstacle(subject: &Subject) -> Option<String> {
    let group = subject.group;
    let is_own = subject.process.map_or(group.is_own, |process| process.is_own);
    if group.is_kernel {
        Some("Part of the kernel, so it stays".into())
    } else if !is_own {
        Some(format!("Belongs to {}, so it stays", group.user))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::processes::Id;

    fn process(number: u32, parent: u32) -> Process {
        Process { id: Id { number, start: 1 }, parent, is_own: true, ..Process::default() }
    }

    fn group(name: &str, processes: Vec<Process>) -> Group {
        let (family, user) = (name.into(), "demo".into());
        Group { name: name.into(), family, user, is_own: true, processes, ..Group::default() }
    }

    #[test]
    fn questions_name_what_ends() {
        assert_eq!(question("firefox", 14), "End firefox and its 14 processes?");
        assert_eq!(question("fish", 1), "End fish?");
    }

    #[test]
    fn what_takes_more_with_it_has_a_warning() {
        let groups = vec![
            group("niri", vec![process(10, 1)]),
            group("ghostty", vec![process(20, 10)]),
            group("fish", vec![process(30, 20), process(31, 20)]),
            group("nix-manager", vec![process(40, 30)]),
        ];
        let moment = Moment { groups, ..Moment::default() };
        let above = above(&moment, 40);
        assert_eq!(above, [40, 30, 20, 10]);
        let warn = |at: usize| {
            let group: &Group = &moment.groups[at];
            warning(group, &group.processes, &above)
        };
        assert!(warn(0).unwrap().contains("All windows"));
        assert!(warn(1).unwrap().contains("Nix Manager"));
        assert!(warn(3).unwrap().contains("this window"));
        // One that runs beside it has nothing to do with it.
        let fish = &moment.groups[2];
        assert_eq!(warning(fish, &fish.processes[1..], &above), None);
        assert!(warning(&group("systemd", Vec::new()), &[], &[]).is_some());
        assert!(warning(&group("Hyprland", Vec::new()), &[], &[]).is_some());
        assert_eq!(warning(&group("firefox", Vec::new()), &[], &[]), None);
    }

    #[test]
    fn what_belongs_to_others_stays() {
        let own = group("fish", vec![process(1, 0)]);
        assert_eq!(obstacle(&Subject { group: &own, process: None }), None);
        let foreign = Group { is_own: false, user: "root".into(), ..own.clone() };
        let subject = Subject { group: &foreign, process: None };
        assert_eq!(obstacle(&subject).unwrap(), "Belongs to root, so it stays");
        let kernel = Group { is_kernel: true, ..foreign };
        assert!(obstacle(&Subject { group: &kernel, process: None }).unwrap().contains("kernel"));
    }

    #[test]
    fn nothing_goes_on_without_a_question() {
        let endings = Rc::<Endings>::default();
        endings.end();
        endings.force();
        endings.wait();
        assert_eq!((endings.stage(), endings.keep(), endings.shown()), (None, false, None));
        let group = group("fish", vec![process(7, 1)]);
        endings.ask(&Moment::default(), "fish".into(), Subject { group: &group, process: None });
        assert_eq!(endings.shown().unwrap().title, "End fish?");
        assert_eq!(endings.closing(), None);
        // Force is no answer to the first question.
        endings.force();
        assert_eq!(endings.stage(), Some(Stage::Asked(None)));
        assert!(endings.keep() && endings.stage().is_none());
        // A warning is still only a question.
        let session = self::group("systemd", vec![process(1, 0)]);
        endings.ask(&Moment::default(), "systemd".into(), Subject { group: &session, process: None });
        assert!(matches!(endings.stage(), Some(Stage::Asked(Some(_)))) && endings.closing().is_none());
    }
}
