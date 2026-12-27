//! Starts the part that needs admin rights. The system asks for the password, this program never sees it.

use std::{
    env,
    io::Read,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
};

use anyhow::Result;
use serde::Deserialize;

use super::{
    ahead,
    explain::{ASK_FOR_HELP, Problem, signal_name},
    known::{self, Known},
    live::Live,
    reasons,
    rules::{self, Facts},
    run::{self, Outcome},
};
use crate::util::Cancel;

const PKEXEC: &str = "/run/wrappers/bin/pkexec";
const SUDO: &str = "/run/wrappers/bin/sudo";
const AGENT: &str = "/run/current-system/sw/bin/pkttyagent";

/// Whether the password can be typed into the terminal that this program runs in.
static ASKS_HERE: AtomicBool = AtomicBool::new(false);

/// Lets the system ask for the password in this terminal if no desktop does that. Whoever asks for it has to leave the
/// terminal alone until `run` says that it is ready, or has ended, and then calls `come_back`.
pub fn ask_here() {
    ASKS_HERE.store(true, Ordering::Relaxed);
}

/// Takes the terminal back from the program that has asked for the password.
pub fn come_back() {
    // SAFETY: Only asks for a number.
    to_front(unsafe { libc::getpgrp() });
}

/// Only the group in front can read what somebody types. Everything here can be called between fork and exec.
fn to_front(group: libc::pid_t) {
    // SAFETY: All of these take numbers and a text that ends with a zero. Whoever is not in front is halted for wanting
    // that, unless it does not listen to the signal.
    unsafe {
        let before = libc::signal(libc::SIGTTOU, libc::SIG_IGN);
        let terminal = libc::open(c"/dev/tty".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
        if terminal >= 0 {
            libc::tcsetpgrp(terminal, group);
            libc::close(terminal);
        }
        libc::signal(libc::SIGTTOU, before);
    }
}

/// The program is in front as soon as it starts, and does not stay there without this one.
fn in_front(command: &mut Command) {
    // SAFETY: See `to_front`. The program has a group of its own by then.
    unsafe {
        command.process_group(0).pre_exec(|| {
            to_front(libc::getpid());
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
}

/// Asks for the password in the terminal, unless a desktop has a window for that. `pkexec` has a part that could do the
/// same, but it asks as root, and since Polkit 127 the answer then belongs to nobody.
struct Agent(Child);

impl Agent {
    fn start() -> Option<Self> {
        let mut command = Command::new(AGENT);
        // It closes its output when it is ready.
        command.args(["--fallback", "--notify-fd", "1"]);
        in_front(command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()));
        let mut child = command.spawn().ok()?;
        let _ = child.stdout.take()?.read_to_end(&mut Vec::new());
        Some(Self(child))
    }

    /// Somebody has closed the question.
    fn is_gone(&mut self) -> bool {
        self.0.try_wait().is_ok_and(|status| status.is_some())
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        if !self.is_gone() {
            // SAFETY: Only takes numbers. It shows again what somebody types before it ends.
            unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) };
        }
        let _ = self.0.wait();
    }
}

/// What the helper says, one of these in every line.
#[derive(Default, Deserialize)]
#[serde(default)]
struct News {
    ready: bool,
    set: bool,
    restart: bool,
    step: String,
    line: String,
    error: String,
    done: Option<i32>,
}

/// What the helper says, without the wrapping. Nothing else says anything in this form.
pub fn words(line: &str) -> Option<String> {
    let news: News = serde_json::from_str(line).ok()?;
    Some(match news {
        News { line, .. } if !line.is_empty() => line,
        News { error, .. } if !error.is_empty() => format!("error: {error}"),
        _ => line.into(),
    })
}

/// How the switch went.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Done {
    /// The new system only starts with the next restart, although it was meant to start now.
    pub needs_restart: bool,
    /// Services that did not start again.
    pub failed: Vec<String>,
}

fn helper() -> PathBuf {
    if cfg!(debug_assertions)
        && let Some(path) = env::var_os("NIX_MANAGER_HELPER")
    {
        return path.into();
    }
    match option_env!("NIX_MANAGER_HELPER_PATH") {
        Some(path) => path.into(),
        None => env::current_exe().unwrap_or_default().with_file_name("nix-manager-helper"),
    }
}

pub fn is_root() -> bool {
    // SAFETY: Only reads a number.
    unsafe { libc::geteuid() == 0 }
}

/// Runs a command as root. `on_ready` is called once the password was right, `on_set` once the change is made and
/// cannot be stopped any more.
pub fn run(
    arguments: &[&str],
    live: &Live,
    cancel: &Cancel,
    on_ready: impl Fn(),
    mut on_set: impl FnMut() -> Result<()>,
) -> Result<Done> {
    if ahead::is_switching() {
        return Err(ahead::another_switch().into());
    }
    let (program, asks_here) = (helper(), ASKS_HERE.load(Ordering::Relaxed));
    let has_sudo = asks_here && Path::new(SUDO).exists();
    let can_ask = !asks_here || Path::new(AGENT).exists();
    let mut agent = None;
    let mut command = if is_root() {
        Command::new(&program)
    } else if Path::new(PKEXEC).exists() && (can_ask || !has_sudo) {
        if asks_here {
            agent = Agent::start();
        }
        let mut command = Command::new(PKEXEC);
        // From a desktop, nobody would see the question that it asks itself. In a terminal, see `Agent`.
        command.arg("--disable-internal-agent").arg(&program);
        command
    } else if has_sudo {
        let mut command = Command::new(SUDO);
        in_front(&mut command);
        command.arg("--").arg(&program);
        command
    } else {
        return Err(Problem::new(
            "This system cannot ask for the password",
            "Add “programs.nix-manager.enable = true” to the configuration. That sets up what is missing.",
        )
        .because("NixOS has no part here that can ask for it.")
        .after_change()
        .into());
    };
    command.args(arguments);
    let mut done = Done::default();
    let (mut is_ready, mut error, mut words, mut code) = (false, String::new(), Vec::new(), None);
    let mut set = Ok(());
    // Once it runs as root, this program could not stop it any more, and it should not either.
    let watched = Cancel::default();
    let outcome = {
        let cancel_until_ready = CancelUntil::new(cancel, &watched);
        run::follow(command, &live.log, &watched, |line| {
            live.lock().silence.end();
            let Ok(news) = serde_json::from_str::<News>(line) else {
                words.push(line.to_string());
                return;
            };
            if news.ready {
                (is_ready, agent) = (true, None);
                cancel_until_ready.end();
                live.lock().is_critical = true;
                on_ready();
            }
            if news.set {
                set = on_set();
            }
            if news.restart {
                done.needs_restart = true;
                live.tell("power", "The new system needs a restart to take over", false);
            }
            if news.done.is_some() {
                code = news.done;
            }
            if !news.error.is_empty() {
                error = news.error;
            }
            if !news.step.is_empty() {
                live.lock().is_open = true;
                let now = match news.step.as_str() {
                    "boot" => "Writing the boot menu",
                    "switch" => "Switching to the new system",
                    "delete" => "Removing generations",
                    "splash" => "Changing the boot splash",
                    _ => "Working",
                };
                live.now(now);
                live.line(now, "");
            }
            if !news.line.is_empty() {
                read(&news.line, live, &mut done);
                words.push(news.line);
            }
        })
    };
    {
        let mut state = live.lock();
        state.is_critical = false;
        // The list of generations and the running system tell how a switch went. Nothing tells that of the splash.
        let is_visible = arguments.first() != Some(&"splash") || code == Some(0);
        state.is_open &= !is_visible || (code.is_none() && error.is_empty());
    }
    let mut outcome = outcome?;
    if !is_ready {
        if agent.as_mut().is_some_and(Agent::is_gone) {
            outcome.code = Some(126);
        }
        return Err(not_started(&outcome, &words).into());
    }
    set.map_err(|error| {
        error.downcast::<Problem>().unwrap_or_else(|error| {
            let advice = "Give the folder to your user, then build once more.";
            Problem::new("flake.lock could not be written", advice)
                .because("The system is new, but your configuration still has the old sources.")
                .showing(format!("{error:#}"))
                .after_change()
        })
    })?;
    // It has begun while somebody typed the password.
    if error == ahead::another_switch().title {
        return Err(ahead::another_switch().into());
    }
    if !error.is_empty() {
        return Err(Problem::new(error, ASK_FOR_HELP)
            .because("The part for admin rights stopped with this.")
            .showing(tail(&words))
            .into());
    }
    match code {
        Some(0) => Ok(done),
        // The system has switched, but some services had trouble. That is no reason to call it failed.
        Some(4) => {
            if done.failed.is_empty() {
                done.failed.push("some services".into());
            }
            Ok(done)
        }
        Some(code) => Err(not_done(code, &words).into()),
        None => Err(cut_off(&outcome).into()),
    }
}

/// Why nothing began.
fn not_started(outcome: &Outcome, words: &[String]) -> Problem {
    match outcome.code {
        Some(126) => Problem::new("The password was not given", "Try again when you have it at hand.")
            .because("The question was closed without an answer."),
        _ if words.iter().any(|line| line.contains("No authentication agent")) => Problem::new(
            "Nothing here can ask for the password",
            "Start the Polkit agent of your desktop. Noctalia has one: “Polkit Agent” in its settings.",
        )
        .because("That needs a small program that belongs to the desktop, and none is running.")
        .after_change(),
        Some(127) => Problem::new("The system said no", "Try again, and look at the keyboard layout.")
            .because("Either the password was wrong, or your user may not do that."),
        _ => Problem::new("The part for admin rights did not start", ASK_FOR_HELP)
            .because(ended(outcome))
            .showing(tail(words)),
    }
}

/// Why the switch did not go well, in the words of `reasons.rs`.
fn not_done(code: i32, words: &[String]) -> Problem {
    let text = format!("code {code}\n{}\n", words.join("\n"));
    let told = rules::first(reasons::SWITCH, &text, "", &Facts::default(), &Known::default());
    let problem = told.map(|(_, problem)| problem).unwrap_or_default();
    // The last lines say more than the first ones.
    if problem.excerpt.is_empty() { problem } else { problem.showing(tail(words)) }
}

/// The part for admin rights is gone, but what it has started can go on without it.
fn cut_off(outcome: &Outcome) -> Problem {
    Problem::new("The switch was cut off", "Try again. That is safe.").because(ended(outcome))
}

fn ended(outcome: &Outcome) -> String {
    match (outcome.code, outcome.signal) {
        (Some(code), _) => format!("It ended with code {code}."),
        (_, Some(signal)) => format!("It was stopped by signal {signal} ({}).", signal_name(signal)),
        _ => "It ended without a word.".into(),
    }
}

/// Passes "Stop" on, but only until the change begins.
struct CancelUntil(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl CancelUntil {
    fn new(from: &Cancel, to: &Cancel) -> Self {
        let ended = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (from, to, flag) = (from.clone(), to.clone(), std::sync::Arc::clone(&ended));
        std::thread::spawn(move || {
            while !flag.load(std::sync::atomic::Ordering::Relaxed) {
                if from.is_cancelled() {
                    to.cancel();
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        });
        Self(ended)
    }

    fn end(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Drop for CancelUntil {
    fn drop(&mut self) {
        self.end();
    }
}

/// The switch says which services it touches. That is worth showing in a friendlier way.
fn read(line: &str, live: &Live, done: &mut Done) {
    let units = |text: &str| -> Vec<String> {
        text.split(", ")
            .map(|unit| unit.trim().trim_end_matches(".service").to_string())
            .filter(|unit| !unit.is_empty())
            .collect()
    };
    if let Some((_, list)) = line.split_once("warning: the following units failed:") {
        done.failed = units(list);
        live.tell("alert", format!("Did not start: {}", known::names(&done.failed)), true);
    } else if let Some((what, list)) = line.split_once(" the following units:") {
        let list = units(list);
        let what = match what.trim() {
            "stopping" => "Stopping",
            "starting" => "Starting",
            "restarting" => "Restarting",
            "reloading" => "Reloading",
            _ => return,
        };
        live.now(format!("{what} {}", known::names(&list)));
        list.iter().for_each(|unit| live.line(unit, what));
    } else if line.starts_with("activating the configuration") {
        live.now("Activating the configuration");
        live.line("Configuration", "Activating");
    } else if line.starts_with("setting up /etc") {
        live.now("Writing the files in /etc");
        live.line("/etc", "Writing");
    }
}

fn tail(words: &[String]) -> String {
    words[words.len().saturating_sub(10)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::{super::explain::Again, *};

    #[test]
    fn services_are_named() {
        let (live, mut done) = (Live::new(&[]), Done::default());
        read("restarting the following units: a.service, b.service, c.service, d.timer", &live, &mut done);
        assert_eq!(live.lock().now, "Restarting a, b and 2 more");
        read("warning: the following units failed: x.service", &live, &mut done);
        assert_eq!(done.failed, ["x"]);
        assert_eq!(live.lock().events.len(), 1);
    }

    #[test]
    fn every_end_of_a_switch_has_a_reason() {
        let title = |code, line: &str| {
            let problem = not_done(code, &["starting".into(), line.into()]);
            assert!(!problem.reason.is_empty() && !problem.advice.is_empty(), "{problem:?}");
            (problem.title, problem.again)
        };
        let full = "OSError: [Errno 28] No space left on device: '/boot/EFI/nixos/initrd'";
        assert_eq!(title(1, full), ("There is no room in /boot".into(), Again::AfterChange));
        assert_eq!(title(1, "Failed to install bootloader").0, "The boot menu could not be written");
        assert_eq!(title(1, "Pre-switch checks failed").0, "NixOS refused to switch");
        assert_eq!(title(2, "Activation script snippet 'agenix' failed (1)").0, "“agenix” did not work");
        assert_eq!(title(2, "Failed to run activate script").0, "A part of the new system did not start");
        assert_eq!(title(11, "Could not acquire lock").0, "Another switch is running");
        let loaded = "Failed to start transient service unit: Unit x.service was already loaded or has a fragment file.";
        assert_eq!(title(1, loaded), ("Another switch is running".into(), Again::Helps));
        assert_eq!(title(3, "strange").0, "The switch did not work");

        let end = |code, signal| Outcome { code, signal, stdout: String::new() };
        assert_eq!(not_started(&end(Some(126), None), &[]).title, "The password was not given");
        assert_eq!(cut_off(&end(None, Some(9))).reason, "It was stopped by signal 9 (killed).");
    }
}
