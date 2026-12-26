//! Remembers every job, so that no result is lost when the program or the computer stops. Each job has a folder of its
//! own: `record.json` says what it was and how it ended, `state.json` how it looked, and `log-000.txt` and so on what
//! Nix and the helper said. `running` is locked for as long as the job runs, and `seen` is there once somebody knows
//! how it ended. `recorder.rs` writes all of this except for `seen`.

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};

use super::{
    ahead::{self, Doubt},
    changed::{Changed, Snapshot},
    check, dots,
    explain::Problem,
    generations,
    lists::Change,
    live::{Live, State},
    place, prepare, store,
    switches::Values,
};
use crate::paths;

pub(super) const RECORD: &str = "record.json";
pub(super) const STATE: &str = "state.json";
pub(super) const RUNNING: &str = "running";
const SEEN: &str = "seen";

const DAY: i64 = 24 * 60 * 60;
/// These stay however old they are, because a clock can be wrong.
const NEWEST: usize = 10;

/// What somebody wanted, so that it can be tried once more.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Task {
    Prepare {
        updates: BTreeMap<String, String>,
        switches: Values,
        #[serde(default)]
        programs: Vec<Change>,
        /// What somebody has said yes to, although it speaks against it.
        #[serde(default)]
        despite: Vec<Doubt>,
    },
    Activate {
        system: String,
        now: bool,
    },
    GoTo {
        number: u32,
        now: bool,
    },
    Delete {
        numbers: Vec<u32>,
    },
    CleanUp,
    Optimise,
    Pull,
    AddProgram {
        attribute: String,
        allows_unfree: bool,
    },
    RemoveProgram {
        name: String,
    },
    UpdatePrograms {
        names: Vec<String>,
    },
    RestorePrograms {
        number: u32,
    },
    SetSplash {
        name: String,
    },
    Dots(dots::Order),
    SignIn,
    /// Written by another version of the program.
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum End {
    Running,
    Worked,
    Failed,
    /// Somebody did not want it any more.
    Stopped,
    /// The program or the computer stopped before the job did.
    CutOff,
    /// Written by another version of the program.
    #[default]
    Unknown,
}

impl Task {
    /// The same once more, although something speaks against it.
    pub fn despite(&self, doubt: Doubt) -> Option<Self> {
        let mut task = self.clone();
        let Self::Prepare { despite, .. } = &mut task else { return None };
        despite.push(doubt);
        Some(task)
    }

    /// The same update without one of its sources, if that leaves anything of it.
    pub fn without(&self, source: &str) -> Option<Self> {
        let mut task = self.clone();
        let Self::Prepare { updates, .. } = &mut task else { return None };
        (updates.remove(source).is_some() && !updates.is_empty()).then_some(task)
    }

    /// The most that it can change. Whatever else is different afterwards, somebody else did.
    pub fn reach(&self) -> Changed {
        match self {
            Self::Prepare { .. } | Self::Pull | Self::SignIn => Changed::Nothing,
            Self::CleanUp | Self::Optimise => Changed::Store,
            Self::Dots(_) => Changed::Dots,
            Self::AddProgram { .. }
            | Self::RemoveProgram { .. }
            | Self::UpdatePrograms { .. }
            | Self::RestorePrograms { .. } => Changed::Programs,
            Self::Delete { .. } => Changed::Profile,
            Self::Activate { .. } | Self::GoTo { .. } | Self::SetSplash { .. } | Self::Unknown => {
                Changed::System
            }
        }
    }

    /// The system that runs once it is done, if it lets one take over at once.
    fn goal(&self) -> Option<String> {
        match self {
            Self::Activate { system, now: true } => Some(system.clone()),
            Self::GoTo { number, now: true } => {
                store::target(Path::new(generations::PROFILES).join(format!("system-{number}-link")))
            }
            _ => None,
        }
    }
}

/// What a job is about. All of it is known before it starts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Subject {
    pub title: String,
    #[serde(deserialize_with = "if_known")]
    pub task: Task,
    /// The sources that it changes: name, and the revision before and after.
    #[serde(deserialize_with = "if_known")]
    pub sources: Vec<(String, String, String)>,
}

impl Subject {
    pub fn new(title: impl Into<String>, task: Task) -> Self {
        Self { title: title.into(), task, sources: Vec::new() }
    }
}

/// What a job was done with.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Versions {
    pub program: String,
    pub system: String,
    pub nix: String,
    pub architecture: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// Grows with every job. The order of times is not certain, because a clock can be set back.
    #[serde(skip)]
    pub number: u32,
    #[serde(flatten)]
    pub subject: Subject,
    /// Seconds since 1970, and how long it took.
    pub started: i64,
    pub ended: i64,
    pub seconds: u64,
    /// The step it ended in.
    pub step: String,
    #[serde(deserialize_with = "if_known")]
    pub end: End,
    /// What came out of it, in a few words, and whether that is a warning.
    pub text: String,
    pub is_bad: bool,
    #[serde(deserialize_with = "if_known")]
    pub problem: Option<Problem>,
    #[serde(deserialize_with = "if_known")]
    pub versions: Versions,
    /// What the computer looked like before.
    #[serde(deserialize_with = "if_known")]
    pub before: Option<Snapshot>,
    /// What the job has changed. Nothing as long as it runs, and in records of older versions.
    #[serde(deserialize_with = "if_known")]
    pub changed: Option<Changed>,
}

/// A newer version may write some of it in another way. The rest is still good.
fn if_known<'de, D: Deserializer<'de>, T: Default + DeserializeOwned>(from: D) -> Result<T, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(from)?).unwrap_or_default())
}

impl Record {
    pub fn is_failure(&self) -> bool {
        matches!(self.end, End::Failed | End::CutOff)
    }

    /// Ends a record that nobody could end any more. A switch goes on without the program, so it can have worked.
    fn cut_off(&mut self, ended: i64, state: &State) {
        self.ended = ended;
        self.seconds = (ended - self.started).try_into().unwrap_or(0);
        let task = &self.subject.task;
        let is_build = matches!(task, Task::Prepare { .. });
        if let Some(changed) = prepare::finished_since(self.started).filter(|_| is_build) {
            (self.end, self.changed) = (End::Worked, Some(changed));
            self.text = "The new system is ready".into();
            return;
        }
        // Files that were changed for a build have been put back since.
        let is_restored = is_build && !prepare::has_leftovers();
        let changed = match &self.before {
            Some(_) if is_restored => Changed::Nothing,
            Some(before) => before.since(state, task.reach()),
            None => Changed::Unknown,
        };
        self.changed = Some(changed);
        let running = store::target(generations::RUNNING);
        if changed == Changed::System && running.is_some() && task.goal() == running {
            self.end = End::Worked;
            self.text = "The switch went on without this window. Your new system is running".into();
            return;
        }
        let problem = interruption(changed);
        (self.end, self.is_bad) = (End::CutOff, true);
        self.text.clone_from(&problem.title);
        self.problem = Some(problem);
    }
}

/// What to say about a job that was cut off.
pub fn interruption(changed: Changed) -> Problem {
    let advice = match changed {
        Changed::Unknown => {
            "It can have gone on without the window. Look at the page Generations before you try again."
        }
        Changed::Profile | Changed::System => "Look at the page Generations before you try again.",
        _ => "Try again.",
    };
    Problem::new("This was interrupted", advice)
        .because("The program or the computer stopped before it was done.")
}

/// The folder with all records.
#[derive(Clone, Debug)]
pub struct History(PathBuf);

impl History {
    pub fn open() -> Self {
        Self::at(paths::state_dir().join("history"))
    }

    pub(super) fn at(folder: PathBuf) -> Self {
        Self(folder)
    }

    pub(super) fn root(&self) -> &Path {
        &self.0
    }

    pub(super) fn folder(&self, number: u32) -> PathBuf {
        self.0.join(number.to_string())
    }

    /// The numbers of all records, the newest first.
    pub(super) fn numbers(&self) -> Vec<u32> {
        let entries = fs::read_dir(&self.0).into_iter().flatten().flatten();
        let mut numbers: Vec<u32> =
            entries.filter_map(|entry| entry.file_name().to_str()?.parse().ok()).collect();
        numbers.sort_unstable_by(|one, other| other.cmp(one));
        numbers
    }

    /// All records that can be read, the newest first.
    pub fn list(&self) -> Vec<Record> {
        self.numbers().into_iter().filter_map(|number| self.read(number)).collect()
    }

    pub fn read(&self, number: u32) -> Option<Record> {
        let folder = self.folder(number);
        // Before the record, because the end is written before the lock goes.
        let is_running = is_running(&folder);
        let mut record: Record = place::recall(&folder.join(RECORD))?;
        record.number = number;
        // A switch goes on without its window, and nobody knows its end before it is there.
        let goes_on = || record.subject.task.reach() >= Changed::Profile && ahead::is_switching();
        if record.end == End::Running && !is_running && !goes_on() {
            let state = place::recall(&folder.join(STATE)).unwrap_or_default();
            record.cut_off(last_change(&folder), &state);
        }
        Some(record)
    }

    /// Writes down how jobs ended that were cut off, before anything else changes the system.
    pub fn settle(&self) {
        for number in self.numbers() {
            let path = self.folder(number).join(RECORD);
            let written: Option<Record> = place::recall(&path);
            if written.is_some_and(|record| record.end == End::Running)
                && let Some(record) = self.read(number).filter(|record| record.end != End::Running)
            {
                let _ = place::remember(&path, &record);
            }
        }
    }

    /// What Nix and the helper said.
    pub fn log(&self, number: u32) -> String {
        let folder = self.folder(number);
        let entries = fs::read_dir(&folder).into_iter().flatten().flatten();
        let mut pieces: Vec<(u32, PathBuf)> = entries
            .filter_map(|entry| Some((piece_number(entry.file_name().to_str()?)?, entry.path())))
            .collect();
        pieces.sort();
        let (mut text, mut next) = (String::new(), 0);
        for (number, path) in pieces {
            if number != next {
                text.push_str("[… the middle is left out …]\n");
            }
            next = number + 1;
            text.push_str(&String::from_utf8_lossy(&fs::read(path).unwrap_or_default()));
        }
        text
    }

    /// How a job looked at its end, or when it was written down for the last time.
    pub fn picture(&self, record: &Record) -> Live {
        let state = place::recall(&self.folder(record.number).join(STATE));
        let state = state.filter(|state: &State| !state.steps.is_empty());
        let live = Live::from(state.unwrap_or_else(|| State::in_step(&record.step)));
        // What was cut off is still in the middle of a step.
        let is_open = live.lock().active_step().is_some();
        if is_open && record.end != End::Running {
            live.finish(record.end == End::Worked);
        }
        live
    }

    /// Remembers that somebody knows how a job ended.
    pub fn see(&self, number: u32) -> io::Result<()> {
        let file = self.folder(number).join(SEEN);
        OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(file).map(drop)
    }

    /// Jobs that ended without anybody knowing, the newest first.
    pub fn missed(&self) -> Vec<Record> {
        let mut records = self.list();
        records.retain(|record| {
            (record.is_failure() || record.end == End::Worked)
                && !self.folder(record.number).join(SEEN).exists()
        });
        records
    }

    /// Forgets jobs that are older than this many days, but never the last failure. With 0 it never forgets any.
    pub(super) fn tidy(&self, days: u32) {
        if days == 0 {
            return;
        }
        let records = self.list();
        let last_failure = records.iter().find(|record| record.is_failure()).map(|record| record.number);
        let now = check::now();
        for number in self.numbers().into_iter().skip(NEWEST) {
            let record = records.iter().find(|record| record.number == number);
            let started = record.map_or_else(|| last_change(&self.folder(number)), |record| record.started);
            let is_old = now - started > i64::from(days) * DAY;
            if is_old && Some(number) != last_failure && !is_running(&self.folder(number)) {
                let _ = fs::remove_dir_all(self.folder(number));
            }
        }
    }
}

pub(super) fn piece_name(number: u32) -> String {
    format!("log-{number:03}.txt")
}

fn piece_number(name: &str) -> Option<u32> {
    name.strip_prefix("log-")?.strip_suffix(".txt")?.parse().ok()
}

/// Whether some process works on this job. The lock goes with the process, however that ends.
fn is_running(folder: &Path) -> bool {
    File::open(folder.join(RUNNING))
        .is_ok_and(|file| matches!(file.try_lock_shared(), Err(fs::TryLockError::WouldBlock)))
}

/// When a job wrote something into its folder for the last time.
fn last_change(folder: &Path) -> i64 {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let entries = entries.filter(|entry| entry.file_name() != SEEN);
    let times =
        entries.filter_map(|entry| entry.metadata().ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok());
    times.max().map_or(0, |time| time.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{engine::live::StepState, util::Scratch};

    fn write(history: &History, number: u32, name: &str, text: &str) {
        fs::create_dir_all(history.folder(number)).unwrap();
        fs::write(history.folder(number).join(name), text).unwrap();
    }

    fn numbers(records: &[Record]) -> Vec<u32> {
        records.iter().map(|record| record.number).collect()
    }

    #[test]
    fn records_of_other_versions_and_broken_ones() {
        let scratch = Scratch::new("records");
        let history = History::at(scratch.0.join("history"));
        assert!(history.list().is_empty());
        write(&history, 1, RECORD, r#"{"title":"Old","task":"CleanUp","end":"Worked"}"#);
        // Every part that this version does not know becomes the one that says nothing.
        let newer = r#"{"title":"New","task":{"Fly":{"to":"the moon"}},"end":"Exploded","sources":7,"started":5,
            "problem":{"title":"It broke","picture":[1]},"versions":[],"mood":"good"}"#;
        write(&history, 2, RECORD, newer);
        write(&history, 3, RECORD, r#"{"title":"Half a rec"#);
        fs::create_dir_all(history.folder(4)).unwrap();
        fs::write(history.root().join("notes.txt"), "not a record").unwrap();

        let records = history.list();
        assert_eq!(numbers(&records), [2, 1]);
        assert_eq!((&records[1].subject.task, records[1].end), (&Task::CleanUp, End::Worked));
        let new = &records[0];
        assert_eq!((&new.subject.title[..], &new.subject.task), ("New", &Task::Unknown));
        assert_eq!((new.end, new.started), (End::Unknown, 5));
        assert_eq!(new.problem.as_ref().map(|problem| &problem.title[..]), Some("It broke"));
        assert_eq!(numbers(&history.missed()), [1]);
        // The next one gets a number that nothing has had.
        assert_eq!(history.numbers()[0], 4);
    }

    #[test]
    fn a_record_without_an_end_is_cut_off() {
        let scratch = Scratch::new("cut-off");
        let history = History::at(scratch.0.clone());
        let begun = r#"{"title":"Switching","end":"Running","step":"Switch"}"#;
        write(&history, 1, RECORD, begun);
        write(&history, 1, RUNNING, "");
        let lock = File::open(history.folder(1).join(RUNNING)).unwrap();
        lock.lock().unwrap();
        assert_eq!(history.read(1).unwrap().end, End::Running);
        assert!(history.missed().is_empty());

        // Closing it is not enough: a program that another test starts in this moment has it open as well.
        lock.unlock().unwrap();
        let record = history.read(1).unwrap();
        assert_eq!(record.end, End::CutOff);
        assert!(record.ended > 0 && record.problem.unwrap().advice.contains("Generations"));
        assert_eq!(numbers(&history.missed()), [1]);
        history.see(1).unwrap();
        assert!(history.missed().is_empty());
    }

    #[test]
    fn a_job_that_was_cut_off_says_what_it_changed() {
        let scratch = Scratch::new("cut-off-changed");
        let history = History::at(scratch.0.clone());
        let before = serde_json::to_string(&Snapshot::now()).unwrap();
        let changed = |task: &str, before: &str, state: &str| {
            let record = format!(r#"{{"task":{task},"end":"Running","before":{before}}}"#);
            write(&history, 1, RECORD, &record);
            write(&history, 1, STATE, state);
            let record = history.read(1).unwrap();
            assert_eq!(record.end, End::CutOff);
            (record.changed.unwrap(), record.problem.unwrap().advice)
        };
        let switch = r#"{"Activate":{"system":"/nix/store/x","now":true}}"#;
        assert_eq!(changed(switch, &before, "{}"), (Changed::Nothing, "Try again.".into()));
        assert_eq!(changed(switch, &before, r#"{"is_open":true}"#).0, Changed::Unknown);
        assert_eq!(changed("\"Pull\"", &before, r#"{"changed":"Configuration"}"#).0, Changed::Configuration);
        // An older version of the program did not look before.
        assert_eq!(changed(switch, "null", "{}").0, Changed::Unknown);
        let build = r#"{"Prepare":{"updates":{},"switches":{}}}"#;
        assert_eq!(changed(build, &before, "{}").0, Changed::Nothing);
    }

    #[test]
    fn another_try_can_be_a_different_one() {
        let update = |names: &[&str], despite: Vec<Doubt>| Task::Prepare {
            updates: names.iter().map(|name| (name.to_string(), "1".to_string())).collect(),
            switches: Values::new(),
            programs: Vec::new(),
            despite,
        };
        let task = update(&["a", "b"], Vec::new());
        assert_eq!(task.without("a"), Some(update(&["b"], Vec::new())));
        assert_eq!(task.without("c"), None);
        assert_eq!(update(&["a"], Vec::new()).without("a"), None);
        assert_eq!(task.despite(Doubt::Disk), Some(update(&["a", "b"], vec![Doubt::Disk])));
        assert_eq!((Task::CleanUp.despite(Doubt::Disk), Task::CleanUp.without("a")), (None, None));
    }

    #[test]
    fn a_job_can_be_shown_without_its_picture() {
        let scratch = Scratch::new("picture");
        let history = History::at(scratch.0.clone());
        let failed = Record { number: 1, step: "Look up".into(), end: End::Failed, ..Record::default() };
        let worked = Record { end: End::Worked, ..failed.clone() };
        for state in ["", "{\"steps\":[]}", "{\"steps\":[{\"name\":\"Look up\",\"state\":\"Active\"}]}"] {
            write(&history, 1, STATE, state);
            for (record, end) in [(&failed, StepState::Failed), (&worked, StepState::Done)] {
                let live = history.picture(record);
                let state = live.lock();
                assert_eq!((&*state.steps[0].name, state.steps[0].state), ("Look up", end));
            }
        }
    }

    #[test]
    fn old_records_go_but_not_the_last_failure() {
        let scratch = Scratch::new("tidy");
        let history = History::at(scratch.0.clone());
        let add = |number: u32, end: &str, started: i64| {
            write(&history, number, RECORD, &format!(r#"{{"end":"{end}","started":{started}}}"#));
        };
        let now = check::now();
        let all = |numbers: std::ops::RangeInclusive<u32>| numbers.rev().collect::<Vec<_>>();
        add(1, "Failed", now - 8 * DAY);
        add(2, "Failed", now - 8 * DAY);
        (3..=20).for_each(|number| add(number, "Worked", now - 8 * DAY));
        (21..=80).for_each(|number| add(number, "Worked", now));
        for keep in [0, 30] {
            history.tidy(keep);
            assert_eq!(history.numbers(), all(1..=80));
        }
        history.tidy(7);
        assert_eq!(history.numbers(), [all(21..=80), vec![2]].concat());

        // A clock that was wrong for a while makes records too old or too new, and the newest ones stay anyway.
        (71..=80).for_each(|number| add(number, "Worked", 0));
        (61..=70).for_each(|number| add(number, "Worked", now + 100 * DAY));
        // Nobody knows when this one was, but its file is new.
        write(&history, 60, RECORD, "?");
        history.tidy(7);
        assert_eq!(history.numbers(), [all(21..=80), vec![2]].concat());
    }

    #[test]
    fn a_job_that_runs_is_never_forgotten() {
        let scratch = Scratch::new("tidy-running");
        let history = History::at(scratch.0.clone());
        write(&history, 1, RECORD, r#"{"end":"Running"}"#);
        write(&history, 1, RUNNING, "");
        let lock = File::open(history.folder(1).join(RUNNING)).unwrap();
        lock.lock().unwrap();
        (2..=60).for_each(|number| write(&history, number, RECORD, r#"{"end":"Worked"}"#));
        history.tidy(7);
        assert_eq!(history.numbers(), (51..=60).rev().chain([1]).collect::<Vec<_>>());
    }
}
