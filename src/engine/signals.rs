//! Ends programs of the user, or lets them stand still for a while. The kernel gives the number of a process that has ended to another one, so a number alone
//! is not enough: every process is held on to first, then its start is compared, and after that nobody else can get the
//! signal.

use std::{
    fmt, io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    time::{Duration, Instant},
};

use super::processes::{self, Id, Process};

/// Why something cannot be ended, in words for the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Gone,
    Itself,
    First,
    Kernel,
    Foreign,
    /// The number of an error that nobody expects.
    Other(i32),
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Gone => "It has already ended.",
            Self::Itself => "This is Nix Manager itself. Close its window instead.",
            Self::First => "The whole system runs below this one. Shut down the computer instead.",
            Self::Kernel => "This is a part of the kernel, and cannot end while the computer runs.",
            Self::Foreign => "It belongs to somebody else, so only an administrator can do that.",
            Self::Other(code) => {
                let error = io::Error::from_raw_os_error(*code);
                return write!(formatter, "The kernel did not allow it: {error}.");
            }
        };
        formatter.write_str(text)
    }
}

impl std::error::Error for Refusal {}

/// One process that is held on to. Even if it ends, nobody else gets its place here.
#[derive(Debug)]
struct Target(OwnedFd);

impl Target {
    fn open(id: Id) -> Result<Self, Refusal> {
        if id.number == std::process::id() {
            return Err(Refusal::Itself);
        }
        if id.number <= 1 {
            return Err(Refusal::First);
        }
        // Safety: this only takes numbers, and what it gives back belongs to nobody else.
        let target = unsafe {
            let file = libc::syscall(libc::SYS_pidfd_open, id.number as libc::pid_t, 0);
            Self(if file < 0 { return Err(refusal()) } else { OwnedFd::from_raw_fd(file as i32) })
        };
        // If this is the right one now, it was the right one when it was taken: it has been there all the time.
        let owner = processes::owner(id).ok_or(Refusal::Gone)?;
        match owner {
            None => Err(Refusal::Kernel),
            Some(owner) if owner != unsafe { libc::getuid() } => Err(Refusal::Foreign),
            Some(_) => Ok(target),
        }
    }

    fn send(&self, signal: i32) -> Result<(), Refusal> {
        let nothing = std::ptr::null::<libc::siginfo_t>();
        // Safety: the file is open for as long as this is here, and without details the kernel fills them in itself.
        let result =
            unsafe { libc::syscall(libc::SYS_pidfd_send_signal, self.0.as_raw_fd(), signal, nothing, 0) };
        match if result < 0 { Err(refusal()) } else { Ok(()) } {
            // That is what everybody wants.
            Err(Refusal::Gone) => Ok(()),
            result => result,
        }
    }
}

/// What the last call to the kernel has complained about.
fn refusal() -> Refusal {
    match io::Error::last_os_error().raw_os_error().unwrap_or(0) {
        libc::ESRCH => Refusal::Gone,
        libc::EPERM => Refusal::Foreign,
        code => Refusal::Other(code),
    }
}

/// Everything that one signal is for: a single process, or all of a program.
#[derive(Debug)]
pub struct Held {
    /// Those that started the others.
    first: Vec<Target>,
    others: Vec<Target>,
}

impl Held {
    /// Nothing happens yet. If one of them must be left alone, all of them are.
    pub fn of(processes: &[Process]) -> Result<Self, Refusal> {
        let mut held = Self { first: Vec::new(), others: Vec::new() };
        for process in processes {
            let has_parent = processes.iter().any(|other| other.id.number == process.parent);
            let list = if has_parent { &mut held.others } else { &mut held.first };
            match Target::open(process.id) {
                Ok(target) => list.push(target),
                Err(Refusal::Gone) => (),
                Err(refusal) => return Err(refusal),
            }
        }
        if held.all().next().is_none() { Err(Refusal::Gone) } else { Ok(held) }
    }

    fn all(&self) -> impl Iterator<Item = &Target> {
        self.first.iter().chain(&self.others)
    }

    /// Asks the program to end, so that it can save its work. A browser ends its pages itself, and would take it for a
    /// crash if they were gone first. So the others are only asked if nobody is left who could do that.
    pub fn ask(&self) -> Result<(), Refusal> {
        let first = left(&self.first, Duration::ZERO);
        let asked = if first.is_empty() { left(&self.others, Duration::ZERO) } else { first };
        asked.into_iter().try_for_each(|target| {
            target.send(libc::SIGTERM)?;
            // One that was halted only hears this once it goes on.
            target.send(libc::SIGCONT)
        })
    }

    /// Ends everything at once. What was not saved is lost.
    pub fn force(&self) -> Result<(), Refusal> {
        self.all().try_for_each(|target| target.send(libc::SIGKILL))
    }

    /// Lets all of them stand still. Nothing gets lost, but nothing goes on either. Those that started the others come
    /// first, so that nobody is left who would do something about that.
    pub fn halt(&self) -> Result<(), Refusal> {
        self.all().try_for_each(|target| target.send(libc::SIGSTOP))
    }

    /// Lets them go on, in the other order.
    pub fn go_on(&self) -> Result<(), Refusal> {
        self.others.iter().chain(&self.first).try_for_each(|target| target.send(libc::SIGCONT))
    }

    /// Waits until all of them are gone, but not longer than this. Says how many are left.
    pub fn wait(&self, time: Duration) -> usize {
        let all: Vec<&Target> = self.all().collect();
        left(all, time).len()
    }
}

/// Those that are still there after this time. It is over earlier if nobody is.
fn left<'a>(targets: impl IntoIterator<Item = &'a Target>, time: Duration) -> Vec<&'a Target> {
    let end = Instant::now() + time;
    let mut targets: Vec<&Target> = targets.into_iter().collect();
    loop {
        let one =
            |target: &&Target| libc::pollfd { fd: target.0.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let mut files: Vec<libc::pollfd> = targets.iter().map(one).collect();
        let rest = end.saturating_duration_since(Instant::now());
        // Rounded up, or the last millisecond would be spent asking all the time.
        let rest_time = rest.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
        // Safety: the list is as long as it says, and the files are open.
        unsafe { libc::poll(files.as_mut_ptr(), files.len() as libc::nfds_t, rest_time) };
        let mut has_ended = files.iter().map(|file| file.revents != 0);
        targets.retain(|_| !has_ended.next().unwrap_or(false));
        if targets.is_empty() || rest.is_zero() {
            return targets;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Child, Command, Stdio};

    use super::*;

    /// Something real that runs until the end of the test.
    struct Run(Child);

    impl Run {
        fn new(script: &str) -> Self {
            let mut command = Command::new("sh");
            Self(command.args(["-c", script]).stdin(Stdio::null()).stdout(Stdio::piped()).spawn().unwrap())
        }

        fn process(&self) -> Process {
            let number = self.0.id();
            let stat = std::fs::read_to_string(format!("/proc/{number}/stat")).unwrap();
            Process { id: Id { number, start: processes::start(&stat).unwrap() }, ..Process::default() }
        }

        /// Waits for a line, so that everything before it is done.
        fn is_ready(&mut self) {
            let mut line = [0; 3];
            std::io::Read::read_exact(self.0.stdout.as_mut().unwrap(), &mut line).unwrap();
        }

        fn signal(&mut self) -> Option<i32> {
            std::os::unix::process::ExitStatusExt::signal(&self.0.wait().unwrap())
        }
    }

    impl Drop for Run {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    const LONG: Duration = Duration::from_secs(10);

    #[test]
    fn a_program_that_listens() {
        let mut run = Run::new("exec sleep 60");
        let ending = Held::of(&[run.process()]).unwrap();
        assert_eq!(ending.wait(Duration::from_millis(20)), 1);
        ending.ask().unwrap();
        assert_eq!((ending.wait(LONG), run.signal()), (0, Some(libc::SIGTERM)));
        // Once more does no harm.
        assert_eq!((ending.ask(), ending.force()), (Ok(()), Ok(())));
    }

    #[test]
    fn a_program_that_does_not_listen() {
        let mut run = Run::new("trap '' TERM; echo ok; while true; do sleep 0.01; done");
        run.is_ready();
        let ending = Held::of(&[run.process()]).unwrap();
        ending.ask().unwrap();
        assert_eq!(ending.wait(Duration::from_millis(100)), 1);
        ending.force().unwrap();
        assert_eq!((ending.wait(LONG), run.signal()), (0, Some(libc::SIGKILL)));
    }

    #[test]
    fn a_program_that_was_halted() {
        let mut run = Run::new("kill -STOP $$; sleep 60");
        let ending = Held::of(&[run.process()]).unwrap();
        ending.ask().unwrap();
        assert_eq!((ending.wait(LONG), run.signal()), (0, Some(libc::SIGTERM)));
    }

    #[test]
    fn a_program_that_stands_still_and_goes_on() {
        let mut run = Run::new("while true; do echo ok; sleep 0.005; done");
        run.is_ready();
        let process = run.process();
        let is_halted = || processes::is_halted(process.id);
        let held = Held::of(std::slice::from_ref(&process)).unwrap();
        // The kernel needs a moment for that.
        let becomes = |wanted: bool| {
            let end = Instant::now() + LONG;
            while is_halted() != Some(wanted) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(2));
            }
            is_halted() == Some(wanted)
        };
        assert_eq!(is_halted(), Some(false));
        held.halt().unwrap();
        assert!(becomes(true));
        held.go_on().unwrap();
        assert!(becomes(false));
        held.force().unwrap();
        assert_eq!((held.wait(LONG), run.signal()), (0, Some(libc::SIGKILL)));
        assert_eq!((is_halted(), held.halt()), (None, Ok(())));
    }

    #[test]
    fn those_that_started_the_others_come_first() {
        let (mut first, mut other) = (Run::new("exec sleep 60"), Run::new("exec sleep 60"));
        let parent = first.process();
        let child = Process { parent: parent.id.number, ..other.process() };
        let ending = Held::of(&[parent, child]).unwrap();
        ending.ask().unwrap();
        assert_eq!(first.signal(), Some(libc::SIGTERM));
        assert_eq!(ending.wait(Duration::from_millis(50)), 1);
        // Nobody has ended it, so it is asked itself.
        ending.ask().unwrap();
        assert_eq!((ending.wait(LONG), other.signal()), (0, Some(libc::SIGTERM)));
    }

    #[test]
    fn never_the_wrong_one() {
        let mut run = Run::new("exec sleep 60");
        let right = run.process();
        // The same number, but another start: this is somebody else now.
        let mut wrong = right.clone();
        wrong.id.start -= 1;
        assert_eq!(Held::of(&[wrong.clone()]).unwrap_err(), Refusal::Gone);
        let at = |number: u32| Process { id: Id { number, start: right.id.start }, ..Process::default() };
        let own = std::process::id();
        for (number, refusal) in [(0, Refusal::First), (1, Refusal::First), (own, Refusal::Itself)] {
            // One of them is enough to keep all the others.
            assert_eq!(Held::of(&[right.clone(), at(number)]).unwrap_err(), refusal);
        }
        // Those that are gone are left out.
        assert_eq!(Held::of(&[wrong, right.clone()]).unwrap().wait(Duration::ZERO), 1);
        run.0.kill().unwrap();
        run.0.wait().unwrap();
        assert_eq!(Held::of(&[right]).unwrap_err(), Refusal::Gone);
    }

    #[test]
    fn refusals_are_sentences() {
        for refusal in [Refusal::Gone, Refusal::Foreign, Refusal::Other(libc::ENOSYS)] {
            assert!(refusal.to_string().ends_with('.'), "{refusal}");
        }
    }
}
