//! Writes a job down while it runs, on a thread of its own. The job only drops its lines into a box and goes on, so that
//! a disk that is full, slow or read-only never holds it up. What is written is described in `history.rs`.

use std::{
    collections::VecDeque,
    fs::{self, DirBuilder, File, OpenOptions, Permissions},
    io::{self, BufWriter, ErrorKind, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    },
    path::PathBuf,
    process::Command,
    sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock},
    thread,
    time::{Duration, Instant},
};

use super::{
    changed::{Changed, Snapshot},
    check,
    explain::Problem,
    generations,
    history::{self, End, History, Record, Subject, Versions},
    live::Live,
    nixlog::Transcript,
    place,
    redact::{self, Secrets},
    root, run, store,
};
use crate::util;

/// How often the box is emptied.
const BEAT: Duration = Duration::from_millis(250);
/// How old the picture of a job can be if the computer stops.
const PICTURE: Duration = Duration::from_secs(5);
/// How many bytes may wait in the box. If the disk is slower than the job, the oldest lines get lost.
const ROOM: usize = 8 << 20;
/// Longer lines lose their middle.
const LINE: usize = 16 << 10;
/// The log is written in pieces of this size. The first and the last ones are kept.
const PIECE: usize = 1 << 20;
const FIRST: u32 = 2;
const LAST: u32 = 4;
/// Kept free for the end of a job, because a full disk is a common reason to fail.
const RESERVE: libc::off_t = 512 << 10;

/// Takes what a job and its programs say. It never waits and never fails.
#[derive(Clone, Default)]
pub struct Log(Option<Arc<Inbox>>);

impl Log {
    pub fn new() -> Self {
        Self(Some(Arc::default()))
    }

    pub fn step(&self, name: &str) {
        self.line(&format!("== {name}"));
    }

    pub fn command(&self, command: &Command) {
        let words = [command.get_program()].into_iter().chain(command.get_args());
        let words = words.map(|word| match word.to_string_lossy() {
            word if word.contains([' ', '"', '\'']) => format!("'{word}'"),
            word => word.into_owned(),
        });
        self.line(&format!("$ {}", words.collect::<Vec<_>>().join(" ")));
    }

    pub fn line(&self, text: &str) {
        if let Some(inbox) = &self.0 {
            inbox.lock().add(text.to_string());
        }
    }
}

/// The box between the job and the thread that writes.
#[derive(Default)]
struct Inbox {
    waiting: Mutex<Waiting>,
    has_ended: Condvar,
}

#[derive(Default)]
struct Waiting {
    lines: VecDeque<String>,
    size: usize,
    lost: usize,
    end: Option<(Ending, async_channel::Sender<()>)>,
}

impl Waiting {
    fn add(&mut self, line: String) {
        self.size += line.len();
        self.lines.push_back(line);
        // One line always stays, however long it is.
        while self.size > ROOM && self.lines.len() > 1 {
            self.size -= self.lines.pop_front().map_or(0, |line| line.len());
            self.lost += 1;
        }
    }
}

impl Inbox {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(|broken| broken.into_inner())
    }

    /// Everything that came in during the last beat.
    fn empty(&self) -> Waiting {
        let waiting = self.lock();
        let result = self.has_ended.wait_timeout_while(waiting, BEAT, |waiting| waiting.end.is_none());
        std::mem::take(&mut *result.unwrap_or_else(|broken| broken.into_inner()).0)
    }
}

/// Where a record is in the history. That is only known once there is a place for it on the disk.
#[derive(Clone, Debug, Default)]
pub struct Ticket(Arc<OnceLock<u32>>);

impl Ticket {
    pub fn number(&self) -> Option<u32> {
        self.0.get().copied()
    }

    /// Whether both belong to the same record.
    pub fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl From<u32> for Ticket {
    fn from(number: u32) -> Self {
        Self(Arc::new(number.into()))
    }
}

/// How a job ended.
#[derive(Clone, Debug)]
pub struct Ending {
    pub end: End,
    /// What came out of it, in a few words, and whether that is a warning.
    pub text: String,
    pub is_bad: bool,
    pub problem: Option<Problem>,
    pub changed: Changed,
    /// Whether somebody was there to see it.
    pub is_seen: bool,
}

/// The record of a job that runs.
pub struct Recorder {
    pub ticket: Ticket,
    live: Live,
    before: Snapshot,
    /// The most that the job can change.
    reach: Changed,
}

impl Recorder {
    /// Begins to write down a job that tells `live` what it does. Those that are older than `keep` days go.
    pub fn start(history: History, keep: u32, subject: Subject, live: &Live) -> Self {
        let (ticket, before, reach) = (Ticket::default(), Snapshot::now(), subject.task.reach());
        if let Some(inbox) = live.log.0.clone() {
            let record = Record {
                subject,
                started: check::now(),
                end: End::Running,
                before: Some(before.clone()),
                ..Record::default()
            };
            let writer = Writer {
                history,
                keep,
                record,
                live: live.clone(),
                start: Instant::now(),
                ticket: ticket.clone(),
                folder: None,
                transcript: Transcript::default(),
                secrets: Secrets::default(),
                is_saved: false,
                drawn: None,
                lost: 0,
            };
            // Without this thread there is no record, but the job goes on.
            let _ = thread::Builder::new().spawn(move || writer.run(&inbox));
        }
        Self { ticket, live: live.clone(), before, reach }
    }

    /// What the job has changed so far.
    pub fn changed(&self) -> Changed {
        self.before.since(&self.live.lock(), self.reach)
    }

    /// Ends the record. The answer comes once everything is on the disk, or cannot get there.
    pub fn end(&self, ending: Ending) -> async_channel::Receiver<()> {
        let (sender, receiver) = async_channel::bounded(1);
        if let Some(inbox) = &self.live.log.0 {
            inbox.lock().end = Some((ending, sender));
            inbox.has_ended.notify_one();
        }
        receiver
    }
}

/// The thread that writes.
struct Writer {
    history: History,
    keep: u32,
    record: Record,
    live: Live,
    start: Instant,
    ticket: Ticket,
    /// Nothing as long as the disk does not want it.
    folder: Option<Folder>,
    transcript: Transcript,
    secrets: Secrets,
    is_saved: bool,
    /// When the picture of the job was written, and what the job had changed by then.
    drawn: Option<(Instant, (Changed, bool))>,
    /// Lines that could not be written, since the last one that could.
    lost: usize,
}

impl Writer {
    fn run(mut self, inbox: &Inbox) {
        self.save();
        self.history.tidy(self.keep);
        self.record.versions = Versions::read();
        self.is_saved = false;
        loop {
            let waiting = inbox.empty();
            self.lost += waiting.lost;
            if let Some((ending, sender)) = waiting.end {
                self.end(ending, &waiting.lines);
                // Nobody has to wait for it.
                let _ = sender.send_blocking(());
                return;
            }
            self.write(&waiting.lines);
            self.follow();
        }
    }

    /// Finds a place for the record, or tries it once more with every beat.
    fn folder(&mut self) -> Option<&mut Folder> {
        if self.folder.is_none()
            && let Ok((number, folder)) = Folder::new(&self.history)
        {
            // It is set only here, and only once.
            let _ = self.ticket.0.set(number);
            self.folder = Some(folder);
        }
        self.folder.as_mut()
    }

    fn write(&mut self, lines: &VecDeque<String>) {
        for line in lines {
            let text = root::words(line).or_else(|| self.transcript.read(line));
            let Some(text) = text else { continue };
            let mut text: String =
                self.secrets.take_out(&text).lines().map(|line| util::shorten(line, LINE) + "\n").collect();
            if self.lost > 0 {
                text = format!("[… lines that are missing here: {} …]\n{text}", self.lost);
            }
            match self.folder().map(|folder| folder.log.write(&text)) {
                Some(Ok(())) => self.lost = 0,
                _ => self.lost += 1,
            }
        }
        if let Some(folder) = &mut self.folder {
            // What does not get through now waits for the next beat.
            let _ = folder.log.flush();
        }
    }

    /// Keeps up with the steps, so that the last one is known if there is no end.
    fn follow(&mut self) {
        if self.step() != self.record.step {
            (self.is_saved, self.drawn) = (false, None);
        }
        if !self.is_saved {
            self.save();
        }
        // What it has changed must be on the disk before the computer can stop.
        let changed = self.changed();
        if self.drawn.is_none_or(|(time, before)| time.elapsed() > PICTURE || before != changed) {
            self.draw();
        }
    }

    fn changed(&self) -> (Changed, bool) {
        let state = self.live.lock();
        (state.changed, state.is_open)
    }

    fn step(&self) -> String {
        self.live.lock().last_step().map_or_else(String::new, |step| step.name.to_string())
    }

    fn save(&mut self) {
        self.record.step = self.step();
        let Some(path) = self.folder().map(|folder| folder.path.join(history::RECORD)) else { return };
        self.is_saved = place::remember(&path, &self.record).is_ok();
    }

    /// Writes down how the job looks.
    fn draw(&mut self) {
        self.drawn = Some((Instant::now(), self.changed()));
        let Some(folder) = &self.folder else { return };
        let state = serde_json::to_vec(&*self.live.lock()).unwrap_or_default();
        let _ = util::write_atomic(&folder.path.join(history::STATE), &state, 0o600);
    }

    fn end(&mut self, ending: Ending, lines: &VecDeque<String>) {
        let clean = |text: &str| redact::secrets(text);
        (self.record.end, self.record.changed) = (ending.end, Some(ending.changed));
        self.record.ended = check::now();
        self.record.seconds = self.start.elapsed().as_secs();
        (self.record.text, self.record.is_bad) = (clean(&ending.text), ending.is_bad);
        self.record.problem = ending.problem.map(|problem| problem.with_texts(clean));
        if let Some(folder) = &self.folder {
            // The disk may be full, and now the room is needed.
            let _ = folder.running.set_len(0);
        }
        self.save();
        self.write(lines);
        self.draw();
        if let Some(number) = self.ticket.number().filter(|_| ending.is_seen) {
            let _ = self.history.see(number);
        }
        if let Some(folder) = self.folder.take() {
            let _ = fs::remove_file(folder.path.join(history::RUNNING));
        }
    }
}

/// The place of one record. Others can see that it is in use for as long as this exists.
struct Folder {
    path: PathBuf,
    running: File,
    log: Pieces,
}

impl Folder {
    fn new(history: &History) -> io::Result<(u32, Self)> {
        DirBuilder::new().recursive(true).mode(0o700).create(history.root())?;
        fs::set_permissions(history.root(), Permissions::from_mode(0o700))?;
        let mut number = history.numbers().first().map_or(1, |last| last + 1);
        // Another process may have taken it in the meantime.
        while let Err(error) = DirBuilder::new().mode(0o700).create(history.folder(number)) {
            if error.kind() != ErrorKind::AlreadyExists {
                return Err(error);
            }
            number += 1;
        }
        let path = history.folder(number);
        let running = lock(&path.join(history::RUNNING)).inspect_err(|_| {
            let _ = fs::remove_dir_all(&path);
        })?;
        let log = Pieces { folder: path.clone(), number: 0, size: 0, file: None };
        Ok((number, Self { path, running, log }))
    }
}

fn lock(path: &PathBuf) -> io::Result<File> {
    let file = create(path)?;
    file.lock()?;
    // SAFETY: The file is open. Without that much room the call does nothing, which is no reason to stop.
    unsafe { libc::posix_fallocate(file.as_raw_fd(), 0, RESERVE) };
    Ok(file)
}

fn create(path: &PathBuf) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

/// A text that can get as long as it wants: the first and the last pieces of it stay.
struct Pieces {
    folder: PathBuf,
    number: u32,
    size: usize,
    file: Option<BufWriter<File>>,
}

impl Pieces {
    fn write(&mut self, text: &str) -> io::Result<()> {
        if self.size >= PIECE {
            self.flush()?;
            (self.file, self.size) = (None, 0);
            self.number += 1;
            if self.number >= FIRST + LAST {
                let _ = fs::remove_file(self.path(self.number - LAST));
            }
        }
        let file = match &mut self.file {
            Some(file) => file,
            None => self.file.insert(BufWriter::new(create(&self.path(self.number))?)),
        };
        file.write_all(text.as_bytes())?;
        self.size += text.len();
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.as_mut().map_or(Ok(()), BufWriter::flush)
    }

    fn path(&self, number: u32) -> PathBuf {
        self.folder.join(history::piece_name(number))
    }
}

impl Versions {
    fn read() -> Self {
        let nix = run::read_within(run::nix(&["--version"]), Duration::from_secs(5)).unwrap_or_default();
        let system = store::target(generations::RUNNING).unwrap_or_default();
        Self {
            program: env!("CARGO_PKG_VERSION").into(),
            system: store::split_name(&system).1.into(),
            nix: nix.split_whitespace().last().unwrap_or_default().into(),
            architecture: std::env::consts::ARCH.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::{history::Task, nixlog},
        util::{Cancel, Scratch},
    };

    const FOLDER: &str = "NIX_MANAGER_TEST_FOLDER";

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    fn wait_for(what: impl Fn() -> bool) {
        let start = Instant::now();
        while !what() {
            assert!(start.elapsed() < Duration::from_secs(20), "it never came");
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn start(history: &History) -> (Recorder, Live) {
        let live = Live::new(&[("Look up", ""), ("Build", "")]);
        (Recorder::start(history.clone(), 30, Subject::new("Building", Task::CleanUp), &live), live)
    }

    fn failure(excerpt: &str) -> Ending {
        let problem = Problem { excerpt: excerpt.into(), ..Problem::new("bad does not build", "Wait") };
        let text = problem.title.clone();
        Ending {
            end: End::Failed,
            text,
            is_bad: true,
            problem: Some(problem),
            changed: Changed::Nothing,
            is_seen: false,
        }
    }

    #[test]
    fn a_job_leaves_a_record_while_it_runs_and_after() {
        let scratch = Scratch::new("recorder");
        let history = History::at(scratch.0.join("state/history"));
        let (recorder, live) = start(&history);
        live.step("Look up", "");
        live.step("Build", "");
        // Colors, bytes that are no text, and a token.
        let script =
            r#"printf '\033[31mred\033[0m caf\351 ghp_abc123\n{"line":"starting"}\n' >&2; echo out; exit 3"#;
        run::follow(shell(script), &live.log, &Cancel::default(), |_| {}).unwrap();
        wait_for(|| history.log(1).contains("it ended with 3"));
        let log = history.log(1);
        assert!(log.starts_with("== Look up\n== Build\n$ sh -c "), "{log}");
        assert!(log.ends_with("\nred caf\u{fffd} [removed]\nstarting\nout\n(it ended with 3)\n"), "{log}");
        wait_for(|| history.read(1).is_some_and(|record| record.step == "Build"));
        assert_eq!(history.read(1).unwrap().end, End::Running);

        live.finish(false);
        recorder.end(failure("glpat-abc")).recv_blocking().unwrap();
        assert_eq!(recorder.ticket.number(), Some(1));
        let record = history.read(1).unwrap();
        assert_eq!(
            (record.end, &record.text[..], &record.step[..]),
            (End::Failed, "bad does not build", "Build")
        );
        assert_eq!(
            (record.problem.unwrap().excerpt, record.subject.task),
            ("[removed]".into(), Task::CleanUp)
        );
        assert_eq!(record.versions.program, env!("CARGO_PKG_VERSION"));
        assert_eq!(history.picture(&history.read(1).unwrap()).lock().steps.len(), 2);

        let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(history.root().into()), mode(history.folder(1))), (0o700, 0o700));
        let files: Vec<PathBuf> =
            fs::read_dir(history.folder(1)).unwrap().map(|entry| entry.unwrap().path()).collect();
        assert_eq!(files.len(), 3, "{files:?}");
        assert!(files.into_iter().all(|file| mode(file) == 0o600));
    }

    #[test]
    fn whoever_saw_the_end_does_not_hear_of_it_again() {
        let scratch = Scratch::new("recorder-seen");
        let history = History::at(scratch.0.clone());
        for (number, is_seen) in [(1, true), (2, false)] {
            let ending = Ending { end: End::Worked, is_seen, ..failure("") };
            start(&history).0.end(ending).recv_blocking().unwrap();
            assert_eq!(history.missed().iter().any(|record| record.number == number), !is_seen);
        }
    }

    #[test]
    fn a_job_goes_on_without_a_place_for_its_record() {
        let scratch = Scratch::new("recorder-nowhere");
        let blocked = scratch.0.join("file");
        fs::write(&blocked, "").unwrap();
        let history = History::at(blocked.join("history"));
        let (recorder, live) = start(&history);
        live.log.line("first");
        recorder.end(failure("")).recv_blocking().unwrap();
        assert_eq!(recorder.ticket.number(), None);

        // The place can also come later.
        let (recorder, live) = start(&history);
        live.log.line("lost");
        thread::sleep(4 * BEAT);
        fs::remove_file(&blocked).unwrap();
        wait_for(|| recorder.ticket.number().is_some());
        live.log.line("kept");
        recorder.end(failure("")).recv_blocking().unwrap();
        assert_eq!(history.log(1), "[… lines that are missing here: 1 …]\nkept\n");
        assert_eq!(history.read(1).unwrap().end, End::Failed);
    }

    #[test]
    fn a_long_log_keeps_its_beginning_and_its_end() {
        let scratch = Scratch::new("recorder-long");
        let history = History::at(scratch.0.clone());
        let (_, Folder { mut log, .. }) = Folder::new(&history).unwrap();
        for number in 0..200_000 {
            log.write(&format!("line {number:06} {}\n", "x".repeat(88))).unwrap();
        }
        log.flush().unwrap();
        let text = history.log(1);
        assert!(text.len() < (FIRST + LAST) as usize * (PIECE + LINE));
        assert!(text.starts_with("line 000000 ") && text.contains("\n[… the middle is left out …]\nline "));
        assert!(text.contains("\nline 199999 "));
    }

    #[test]
    fn a_slow_disk_never_holds_a_job_up() {
        let mut waiting = Waiting::default();
        (0..100).for_each(|number| waiting.add(format!("{number:03}{}", "x".repeat(ROOM / 10))));
        assert!(waiting.size <= ROOM);
        assert_eq!(waiting.lines.len() + waiting.lost, 100);
        assert!(waiting.lines.back().unwrap().starts_with("099"));
        waiting.add("y".repeat(2 * ROOM));
        assert_eq!((waiting.lines.len(), waiting.lost), (1, 100));
    }

    #[test]
    fn the_log_of_nix_can_be_read() {
        let scratch = Scratch::new("recorder-nix");
        let history = History::at(scratch.0.clone());
        let (recorder, live) = start(&history);
        let script = r#"cat >&2 <<'END'
@nix {"action":"start","id":4,"level":3,"text":"building","type":105,"fields":["/nix/store/4q77zqfavri7qgnhcsla2lhjbplxqjdv-bad-1.0.drv"]}
@nix {"action":"result","id":4,"type":101,"fields":["compiling"]}
@nix {"action":"result","id":4,"type":105,"fields":[1,2,3,4]}
END"#;
        nixlog::follow(shell(script), &Cancel::default(), &mut nixlog::Reader::new(&live)).unwrap();
        recorder.end(failure("")).recv_blocking().unwrap();
        let log = history.log(1);
        let end =
            "\nbuilding '/nix/store/4q77zqfavri7qgnhcsla2lhjbplxqjdv-bad-1.0.drv'\nbad-1.0> compiling\n";
        assert!(log.ends_with(end), "{log}");
    }

    /// Not a test, but the job of another process that the next test kills.
    #[test]
    fn works_until_it_is_killed() {
        let Some(folder) = std::env::var_os(FOLDER) else { return };
        let (_recorder, live) = start(&History::at(folder.into()));
        live.step("Build", "");
        live.log.line("so far");
        thread::sleep(Duration::from_secs(60));
    }

    #[test]
    fn a_killed_process_leaves_a_job_that_was_cut_off() {
        let scratch = Scratch::new("recorder-killed");
        let history = History::at(scratch.0.clone());
        let module = module_path!().split_once("::").unwrap().1;
        let mut other = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("{module}::works_until_it_is_killed")])
            .env(FOLDER, &scratch.0)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let has_begun =
            || history.log(1).contains("so far") && !history.read(1).unwrap().versions.program.is_empty();
        wait_for(has_begun);
        assert_eq!(history.read(1).unwrap().end, End::Running);
        // Both work at the same time, and neither gets in the way of the other.
        start(&history).0.end(failure("")).recv_blocking().unwrap();
        assert_eq!(history.numbers(), [2, 1]);

        other.kill().unwrap();
        other.wait().unwrap();
        let record = history.read(1).unwrap();
        assert_eq!(
            (record.end, &record.step[..], &record.text[..]),
            (End::CutOff, "Build", "This was interrupted")
        );
        assert_eq!(history.log(1), "== Build\nso far\n");
        assert_eq!(history.missed().len(), 2);
    }
}
