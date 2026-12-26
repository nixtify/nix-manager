//! The small part that runs as root, started through Polkit after the system asked for the password. It knows a handful
//! of commands, checks everything it is given, and says what it does in lines of JSON.

use std::{
    env, fs,
    fs::TryLockError,
    io::{BufRead, BufReader, Write},
    os::unix::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{self, Command, ExitCode, Stdio},
};

use anyhow::{Context, Result, bail};
use serde_json::json;

const STORE: &str = "/nix/store";
const PROFILES: &str = "/nix/var/nix/profiles";
const TOOLS: &str = "/run/current-system/sw/bin";
/// What the configuration wants to happen after an update, see `programs.nix-manager.afterUpdate`.
const AFTERWARDS: &str = "/etc/nix-manager/after-update";
/// NixOS uses the same name, so that two programs cannot switch at the same time.
const UNIT: &str = "nixos-rebuild-switch-to-configuration";
/// Every switch holds this file for as long as it lasts, whoever has started it.
const LOCK: &str = "/run/nixos/switch-to-configuration.lock";

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match run(&words) {
        Ok(code) => {
            say(json!({ "done": code }));
            ExitCode::from(u8::try_from(code).unwrap_or(1))
        }
        Err(error) => {
            say(json!({ "error": format!("{error:#}") }));
            ExitCode::from(1)
        }
    }
}

/// Nobody has to listen. A switch goes on even if the window is gone, for example because the desktop started again.
fn say(line: serde_json::Value) {
    let _ = writeln!(std::io::stderr(), "{line}");
}

fn run(words: &[&str]) -> Result<i32> {
    // SAFETY: Only reads a number.
    if unsafe { libc::geteuid() } != 0 {
        bail!("This part needs admin rights");
    }
    leave_session(words)?;
    // The first line means that the password was right.
    say(json!({ "ready": true }));
    match words {
        ["activate", system, action @ ("switch" | "boot")] => activate(&checked_system(system)?, action),
        ["generation", number, action @ ("switch" | "boot")] => {
            let link = generation(number)?;
            let system = checked_system(&fs::canonicalize(&link)?.to_string_lossy())?;
            use_profile(&["--switch-generation", number])?;
            say(json!({ "set": true }));
            switch(&system, action)
        }
        ["clean", numbers @ ..] if !numbers.is_empty() => clean(numbers),
        ["splash", name] => splash(name),
        _ => bail!("Unknown command"),
    }
}

/// Starts this program once more, outside of the session of the user. Otherwise it would end together with that, for
/// example because the desktop crashes, and the system would stay in the middle of a switch.
fn leave_session(words: &[&str]) -> Result<()> {
    // The number of the process stays the same, so this happens only once.
    let unit = format!("nix-manager-{}.scope", process::id());
    let is_outside = fs::read_to_string("/proc/self/cgroup")?.lines().any(|line| line.ends_with(&unit));
    if is_outside || !Path::new("/run/systemd/system").is_dir() {
        return Ok(());
    }
    let mut command = tool("systemd-run");
    command.args(["--scope", "--collect", "--no-ask-password", "--quiet", &format!("--unit={unit}"), "--"]);
    Err(command.arg(env::current_exe()?).args(words).exec()).context("Cannot leave the session")
}

/// Another switch would refuse this one in the middle, after the list of generations has changed.
fn check_free() -> Result<()> {
    // Nobody has switched since the start if the file is not there.
    let Ok(lock) = fs::File::open(LOCK) else { return Ok(()) };
    if matches!(lock.try_lock(), Err(TryLockError::WouldBlock)) {
        bail!("Another switch is running");
    }
    Ok(())
}

/// Only something in the store that is a whole system.
fn checked_system(path: &str) -> Result<PathBuf> {
    let real = fs::canonicalize(path).with_context(|| format!("{path} does not exist"))?;
    let is_direct = real.parent() == Some(Path::new(STORE));
    if !is_direct || real != Path::new(path) || switcher(&real).is_none() {
        bail!("{path} is not a system");
    }
    Ok(real)
}

/// The program that lets a system take over. Anybody can add a link to the store, so what counts is where it ends. From
/// there on nobody can change anything.
fn switcher(system: &Path) -> Option<PathBuf> {
    let program = fs::canonicalize(system.join("bin/switch-to-configuration")).ok()?;
    (program.starts_with(STORE) && program.is_file()).then_some(program)
}

fn generation(number: &str) -> Result<PathBuf> {
    let _: u32 = number.parse().with_context(|| format!("{number} is not a number"))?;
    let link = Path::new(PROFILES).join(format!("system-{number}-link"));
    if !link.is_symlink() {
        bail!("There is no generation {number}");
    }
    Ok(link)
}

fn activate(system: &Path, action: &str) -> Result<i32> {
    use_profile(&["--set", &system.to_string_lossy()])?;
    say(json!({ "set": true }));
    let code = switch(system, action)?;
    // With 4, the new system is there and some services had trouble.
    if matches!(code, 0 | 4) && Path::new(AFTERWARDS).is_file() {
        let status = tool("sh").arg(AFTERWARDS).stdout(Stdio::null()).stderr(Stdio::null()).status();
        // The switch has worked all the same.
        if !status.is_ok_and(|status| status.success()) {
            say(json!({ "line": "The commands of programs.nix-manager.afterUpdate have failed" }));
        }
    }
    Ok(code)
}

fn use_profile(arguments: &[&str]) -> Result<()> {
    check_free()?;
    let profile = format!("{PROFILES}/system");
    let status =
        tool("nix-env").args(["--profile", &profile]).args(arguments).stdout(Stdio::null()).status()?;
    if !status.success() {
        bail!("The list of generations could not be changed");
    }
    Ok(())
}

/// A program of the running system, found by its full path and started without anything from the user's surroundings.
fn tool(name: &str) -> Command {
    let mut command = Command::new(format!("{TOOLS}/{name}"));
    command
        .env_clear()
        .env("PATH", format!("{TOOLS}:/run/current-system/sw/sbin"))
        .env("LC_ALL", "C.UTF-8")
        .env("HOME", "/root");
    command.stdin(Stdio::null());
    command
}

/// Lets the new system take over. It runs as a service, so that it goes on even if the window is closed by it.
fn switch(system: &Path, action: &str) -> Result<i32> {
    let program = switcher(system).context("This is not a system")?;
    let has_systemd = Path::new("/run/systemd/system").is_dir();
    let mut command = if has_systemd {
        let mut command = tool("systemd-run");
        command.args([
            "--collect",
            "--no-ask-password",
            "--pipe",
            "--quiet",
            "--wait",
            "--service-type=exec",
        ]);
        command.args(["-E", "LOCALE_ARCHIVE=/run/current-system/sw/lib/locale/locale-archive"]);
        command.args(["-E", "NIXOS_INSTALL_BOOTLOADER=0"]);
        command.arg(format!("--unit={UNIT}")).arg(&program);
        command
    } else {
        let mut command = Command::new(&program);
        command.env_clear().env("PATH", TOOLS).env("NIXOS_INSTALL_BOOTLOADER", "0").stdin(Stdio::null());
        command
    };
    command.arg(action);
    say(json!({ "step": if action == "boot" { "boot" } else { "switch" } }));
    let code = forward(command)?;
    // The new system may differ so much that it can only be started, not switched to.
    if code == 100 && action == "switch" {
        say(json!({ "restart": true }));
        return switch(system, "boot");
    }
    Ok(code)
}

fn forward(mut command: Command) -> Result<i32> {
    let mut child =
        command.stdout(Stdio::null()).stderr(Stdio::piped()).spawn().context("Cannot start the switch")?;
    let stderr = child.stderr.take().context("no output")?;
    for line in BufReader::new(stderr).split(b'\n') {
        let Ok(line) = line else { break };
        let line = String::from_utf8_lossy(&line);
        if !line.trim().is_empty() {
            say(json!({ "line": line.trim_end() }));
        }
    }
    Ok(child.wait()?.code().unwrap_or(1))
}

/// Removes generations. The boot menu is written again afterwards, because it would still offer them.
fn clean(numbers: &[&str]) -> Result<i32> {
    let profile = Path::new(PROFILES).join("system");
    let current = fs::canonicalize(&profile)?;
    let next = fs::read_link(&profile)?;
    let links = numbers.iter().map(|number| generation(number)).collect::<Result<Vec<_>>>()?;
    // The same system can be there twice. One of them has to stay if it is in use.
    let staying: Vec<PathBuf> = fs::read_dir(PROFILES)?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_symlink() && *path != profile && !links.contains(path))
        .filter_map(|path| fs::canonicalize(path).ok())
        .collect();
    for link in &links {
        let system = fs::canonicalize(link).ok();
        let in_use = [real("/run/current-system"), real("/run/booted-system")];
        let is_last = system.as_ref().is_some_and(|system| !staying.contains(system));
        if link.file_name() == next.file_name() || (is_last && in_use.contains(&system)) {
            bail!("{} is in use", link.display());
        }
    }
    say(json!({ "step": "delete" }));
    use_profile(&[&["--delete-generations"], numbers].concat())?;
    say(json!({ "set": true }));
    switch(&current, "boot")
}

fn real(path: &str) -> Option<PathBuf> {
    fs::canonicalize(path).ok()
}

/// Chooses the picture that is shown while the computer starts, if the system has the tool for that.
fn splash(name: &str) -> Result<i32> {
    let plain = |name: &str| {
        !name.is_empty()
            && !name.starts_with(['-', '.'])
            && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
    };
    let arguments = match name {
        "--reset" => vec!["reset"],
        _ if plain(name) => vec!["set", name],
        _ => bail!("{name} is not a name"),
    };
    // Only a program that belongs to root may run as root.
    if !fs::metadata(Path::new(TOOLS).join("plmf")).is_ok_and(|data| data.uid() == 0) {
        bail!("This system cannot change its boot splash");
    }
    say(json!({ "step": "splash" }));
    let mut command = tool("plmf");
    command.args(arguments);
    forward(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strange_input_is_refused() {
        assert!(checked_system("/etc").is_err());
        assert!(checked_system("/nix/store/../../etc").is_err());
        assert!(generation("1; rm").is_err());
        assert!(generation("../1").is_err());
        assert!(clean(&["x"]).is_err());
        assert!(
            ["..", "-x", "a/b", ""].iter().all(|name| {
                splash(name).is_err_and(|error| error.to_string().ends_with("is not a name"))
            })
        );
    }
}
