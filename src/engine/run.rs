//! Starts other programs. Arguments are always a list, never a line for a shell.

use std::{
    fmt,
    io::{BufRead, BufReader, Read, Write},
    os::unix::process::{CommandExt, ExitStatusExt},
    process::{Child, Command, Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};

use super::recorder::Log;
use crate::util::Cancel;

/// How long a program may take to end after it was asked to.
const PATIENCE: Duration = Duration::from_secs(8);

/// A Nix command that works the same whatever the user's own settings say.
pub fn nix(arguments: &[&str]) -> Command {
    let mut command = Command::new("nix");
    command.args(["--extra-experimental-features", "nix-command flakes"]).args(arguments);
    clean(&mut command);
    command
}

pub fn git(repository: &std::path::Path, arguments: &[&str]) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(repository).args(arguments);
    clean(&mut command);
    command
}

/// Texts of other programs are read by this one, so they must not depend on the language. Nothing may ask on a terminal.
pub fn clean(command: &mut Command) {
    command
        .env("LC_ALL", "C.UTF-8")
        .env("NO_COLOR", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null());
}

/// Runs a short command to its end, with something to read for it.
pub fn output(mut command: Command, input: &[u8]) -> Result<Output> {
    let failed = format!("Cannot start {}", command.get_program().to_string_lossy());
    if input.is_empty() {
        return command.output().context(failed);
    }
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().context(failed)?;
    let mut pipe = child.stdin.take();
    let output = thread::scope(|scope| {
        // On a thread of its own, because both sides would wait for each other with a lot of text.
        scope.spawn(move || pipe.as_mut().map(|pipe| pipe.write_all(input)));
        child.wait_with_output()
    });
    Ok(output?)
}

/// Runs a short command and returns what it prints. If it fails, the error is what it had to say about that.
pub fn read(command: Command) -> Result<String> {
    read_with(command, "")
}

/// Like `read`, with something to read for the program as well.
pub fn read_with(command: Command, input: &str) -> Result<String> {
    let name = command.get_program().to_string_lossy().into_owned();
    text(&output(command, input.as_bytes())?, &name)
}

fn text(output: &Output, name: &str) -> Result<String> {
    if !output.status.success() {
        return Err(Said::new(&String::from_utf8_lossy(&output.stderr), name).into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Like `read`, but gives up after a while. For everything that talks to the network.
pub fn read_within(command: Command, limit: Duration) -> Result<String> {
    let name = command.get_program().to_string_lossy().into_owned();
    text(&output_within(command, limit)?, &name)
}

/// Like `output`, but gives up after a while.
pub fn output_within(mut command: Command, limit: Duration) -> Result<Output> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .with_context(|| format!("Cannot start {name}"))?;
    let collect = |pipe: Option<Box<dyn Read + Send>>| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let out = collect(child.stdout.take().map(|pipe| Box::new(pipe) as _));
    let err = collect(child.stderr.take().map(|pipe| Box::new(pipe) as _));
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() > limit {
            signal(&child, libc::SIGKILL);
            let _ = child.wait();
            bail!("No answer after {} seconds", limit.as_secs());
        }
        thread::sleep(Duration::from_millis(15));
    };
    let (stdout, stderr) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    Ok(Output { status, stdout, stderr })
}

/// What a long command left behind.
pub struct Outcome {
    /// Nothing if it did not end by itself. Then there is the signal that ended it.
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub stdout: String,
}

impl Outcome {
    pub fn is_ok(&self) -> bool {
        self.code == Some(0)
    }
}

/// Runs a long command and passes on every line of its error output, which is where progress goes. "Stop" ends it
/// together with everything it started. The log gets everything.
pub fn follow(
    mut command: Command,
    log: &Log,
    cancel: &Cancel,
    mut line: impl FnMut(&str),
) -> Result<Outcome> {
    cancel.check()?;
    log.command(&command);
    let name = command.get_program().to_string_lossy().into_owned();
    // SAFETY: `prctl` is allowed between fork and exec. It only asks to be told when this program ends.
    unsafe {
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGINT);
            Ok(())
        });
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .with_context(|| format!("Cannot start {name}"))?;
    let stdout = child.stdout.take().context("no output")?;
    let stderr = child.stderr.take().context("no output")?;
    let printed = thread::spawn(move || {
        let mut text = String::new();
        let _ = BufReader::new(stdout).read_to_string(&mut text);
        text
    });
    let ended = Arc::new(AtomicBool::new(false));
    let guard = {
        let (ended, cancel, pid) = (Arc::clone(&ended), cancel.clone(), child.id() as i32);
        thread::spawn(move || {
            // How often it was asked to stop, and when that began.
            let (mut times, mut since) = (0, Instant::now());
            while !ended.load(Ordering::Relaxed) {
                if cancel.is_cancelled() {
                    if times == 0 {
                        since = Instant::now();
                    }
                    // Most programs clean up when they are asked to stop. Some never do.
                    if since.elapsed() > PATIENCE {
                        send(pid, libc::SIGKILL);
                    } else if since.elapsed() >= Duration::from_secs(times) {
                        // A shell that starts something in this moment misses it, so it is asked again every second.
                        send(pid, libc::SIGINT);
                        times += 1;
                    }
                }
                thread::sleep(Duration::from_millis(50));
            }
        })
    };
    let mut reader = BufReader::with_capacity(1 << 16, stderr);
    let mut bytes = Vec::new();
    while reader.read_until(b'\n', &mut bytes).unwrap_or(0) > 0 {
        let text = String::from_utf8_lossy(&bytes);
        let text = text.trim_end_matches(['\n', '\r']);
        log.line(text);
        line(text);
        bytes.clear();
    }
    let status = child.wait();
    ended.store(true, Ordering::Relaxed);
    let _ = guard.join();
    let stdout = printed.join().unwrap_or_default();
    stdout.lines().for_each(|text| log.line(text));
    cancel.check()?;
    let status = status?;
    let (code, signal) = (status.code(), status.signal());
    match (code, signal) {
        (Some(0), _) => {}
        (Some(code), _) => log.line(&format!("(it ended with {code})")),
        (None, signal) => log.line(&format!("(it was ended by signal {})", signal.unwrap_or_default())),
    }
    Ok(Outcome { code, signal, stdout })
}

fn signal(child: &Child, number: i32) {
    send(child.id() as i32, number);
}

/// Reaches the whole group that belongs to the process.
fn send(pid: i32, number: i32) {
    // SAFETY: `kill` only takes numbers. The group exists for as long as its leader has not been waited for.
    unsafe {
        libc::kill(-pid, number);
    }
}

/// What a short command said before it failed.
#[derive(Debug)]
pub struct Said {
    /// The line that says what went wrong, which is usually one of the last ones.
    line: String,
    /// All of it. Git often has the reason of its last line in the one before.
    pub all: String,
}

impl Said {
    fn new(text: &str, name: &str) -> Self {
        let lines: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
        let is_error = |line: &&&str| line.starts_with("error:") || line.starts_with("fatal:");
        let line = lines.iter().rev().find(is_error).or(lines.last()).copied().unwrap_or_default();
        let line = line.trim_start_matches("error:").trim_start_matches("fatal:").trim();
        let line = if line.is_empty() { format!("{name} did not work") } else { line.to_string() };
        Self { all: if lines.is_empty() { line.clone() } else { lines.join("\n") }, line }
    }
}

impl fmt::Display for Said {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str(&self.line)
    }
}

impl std::error::Error for Said {}

/// Everything that an error knows, for those who look for its reason.
pub fn said(error: &anyhow::Error) -> String {
    let all = error.chain().find_map(|cause| cause.downcast_ref::<Said>()).map(|said| said.all.clone());
    all.map_or_else(|| format!("{error:#}"), |all| format!("{error:#}\n{all}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn errors_are_what_the_program_said() {
        let error = read(shell("echo working >&2; echo 'error: no such thing' >&2; exit 1")).unwrap_err();
        assert_eq!(error.to_string(), "no such thing");
        assert_eq!(read(shell("exit 1")).unwrap_err().to_string(), "sh did not work");
    }

    #[test]
    fn slow_programs_are_given_up() {
        let start = Instant::now();
        assert!(read_within(shell("sleep 20"), Duration::from_millis(100)).is_err());
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn stopping_reaches_what_was_started() {
        let cancel = Cancel::default();
        let start = Instant::now();
        let result =
            follow(shell("echo ready >&2; sleep 20 | cat"), &Log::default(), &cancel, |_| cancel.cancel());
        assert!(result.is_err());
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
