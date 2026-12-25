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
    check, dots,
    explain::Problem,
    lists::Change,
    live::{Live, State},
    place, prepare, storage,
    switches::Values,
};
use crate::paths;

pub(super) const RECORD: &str = "record.json";
pub(super) const STATE: &str = "state.json";
pub(super) const RUNNING: &str = "running";
const SEEN: &str = "seen";

/// How many jobs are remembered, and for how long.
const KEPT: usize = 50;
const AGE: i64 = 90 * 24 * 60 * 60;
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
}

/// A newer version may write some of it in another way. The rest is still good.
fn if_known<'de, D: Deserializer<'de>, T: Default + DeserializeOwned>(from: D) -> Result<T, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(from)?).unwrap_or_default())
}

impl Record {
    pub fn is_failure(&self) -> bool {
        matches!(self.end, End::Failed | End::CutOff)
    }

    /// Ends a record that nobody could end any more.
    fn cut_off(&mut self, ended: i64) {
        let problem = interruption(&self.step);
        (self.end, self.ended, self.is_bad) = (End::CutOff, ended, true);
        self.seconds = (ended - self.started).try_into().unwrap_or(0);
        self.text.clone_from(&problem.title);
        self.problem = Some(problem);
    }
}

/// What to say about a job that was cut off in this step.
pub fn interruption(step: &str) -> Problem {
    let title = "This was interrupted";
    if step == prepare::SWITCH || step == storage::REMOVE {
        return Problem::new(
            title,
            "The program or the computer stopped while the system was being changed. That can have gone on without \
             the window, so look at the page Generations before you try again.",
        );
    }
    Problem::new(
        title,
        "The program or the computer stopped before this was done. Your system is as it was before.",
    )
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
        if record.end == End::Running && !is_running {
            record.cut_off(last_change(&folder));
        }
        Some(record)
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

    /// Forgets old jobs, but never the last failure.
    pub(super) fn tidy(&self) {
        let records = self.list();
        let last_failure = records.iter().find(|record| record.is_failure()).map(|record| record.number);
        let now = check::now();
        for (at, number) in self.numbers().into_iter().enumerate() {
            let is_old = || {
                let record = records.iter().find(|record| record.number == number);
                at >= NEWEST && record.is_some_and(|record| now - record.started > AGE)
            };
            if (at >= KEPT || is_old()) && Some(number) != last_failure && !is_running(&self.folder(number)) {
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

/// When something was written into a folder for the last time.
fn last_change(folder: &Path) -> i64 {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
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

        drop(lock);
        let record = history.read(1).unwrap();
        assert_eq!(record.end, End::CutOff);
        assert!(record.ended > 0 && record.problem.unwrap().advice.contains("Generations"));
        assert_eq!(numbers(&history.missed()), [1]);
        history.see(1).unwrap();
        assert!(history.missed().is_empty());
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
        add(1, "Failed", now);
        add(2, "Failed", now);
        (3..=60).for_each(|number| add(number, "Worked", now));
        history.tidy();
        assert_eq!(history.numbers().len(), KEPT + 1);
        assert_eq!(history.numbers().last(), Some(&2));

        // A clock that was wrong for a while makes records too old or too new, and the newest ones stay anyway.
        (51..=60).for_each(|number| add(number, "Worked", 0));
        (41..=50).for_each(|number| add(number, "Worked", now + 10 * AGE));
        (31..=40).for_each(|number| add(number, "Worked", now - AGE - 1));
        history.tidy();
        let expected: Vec<u32> = (41..=60).rev().chain((11..=30).rev()).chain([2]).collect();
        assert_eq!(history.numbers(), expected);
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
        history.tidy();
        assert_eq!(history.numbers().last(), Some(&1));
    }
}
