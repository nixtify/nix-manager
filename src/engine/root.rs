//! Starts the part that needs admin rights. The system asks for the password, this program never sees it.

use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result};
use serde::Deserialize;

use super::{explain::Problem, live::Live, run};
use crate::util::Cancel;

const PKEXEC: &str = "/run/wrappers/bin/pkexec";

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

fn is_root() -> bool {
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
    let program = helper();
    let mut command = if is_root() {
        Command::new(&program)
    } else if Path::new(PKEXEC).exists() {
        let mut command = Command::new(PKEXEC);
        command.arg(&program);
        command
    } else {
        return Err(Problem::new(
            "This system cannot ask for the password",
            "Add “programs.nix-manager.enable = true” to the configuration. That sets up what is missing.",
        )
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
            let Ok(news) = serde_json::from_str::<News>(line) else {
                words.push(line.to_string());
                return;
            };
            if news.ready {
                is_ready = true;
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
    live.lock().is_critical = false;
    let outcome = outcome?;
    if !is_ready {
        return Err(match outcome.code {
            Some(126) => Problem::new("The password was not given", "Nothing was changed."),
            _ if words.iter().any(|line| line.contains("No authentication agent")) => Problem::new(
                "Nothing here can ask for the password",
                "Your desktop needs a Polkit agent. Noctalia has one: switch on “Polkit Agent” in its settings. Nothing was changed.",
            ),
            Some(127) => {
                Problem::new("The system said no", "This user may not do that. Nothing was changed.")
            }
            _ => Problem {
                title: "The part for admin rights did not start".into(),
                advice: "Nothing was changed.".into(),
                excerpt: tail(&words),
            },
        }
        .into());
    }
    set.context("The system was changed, but the configuration folder was not")?;
    if !error.is_empty() {
        return Err(Problem { title: error, advice: String::new(), excerpt: tail(&words) }.into());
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
        _ => Err(Problem {
            title: "The new system could not take over completely".into(),
            advice: "It is in the list of generations. You can go back to the one before at any time.".into(),
            excerpt: tail(&words),
        }
        .into()),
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
    let named = |units: &[String]| match units {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [one, two, rest @ ..] => format!("{one}, {two} and {} more", rest.len()),
    };
    if let Some((_, list)) = line.split_once("warning: the following units failed:") {
        done.failed = units(list);
        live.tell("alert", format!("Did not start: {}", named(&done.failed)), true);
    } else if let Some((what, list)) = line.split_once(" the following units:") {
        let list = units(list);
        let what = match what.trim() {
            "stopping" => "Stopping",
            "starting" => "Starting",
            "restarting" => "Restarting",
            "reloading" => "Reloading",
            _ => return,
        };
        live.now(format!("{what} {}", named(&list)));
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
    use super::*;

    #[test]
    fn services_are_named() {
        let (live, mut done) = (Live::new(&[]), Done::default());
        read("restarting the following units: a.service, b.service, c.service, d.timer", &live, &mut done);
        assert_eq!(live.lock().now, "Restarting a, b and 2 more");
        read("warning: the following units failed: x.service", &live, &mut done);
        assert_eq!(done.failed, ["x"]);
        assert_eq!(live.lock().events.len(), 1);
    }
}
