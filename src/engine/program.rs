//! What a process is, in words that people know. The kernel cuts names off after 15 letters, Nixpkgs hides many
//! programs behind another one, and a script has the name of the language that it is written in.

use std::{path::Path, sync::Arc};

use super::store::{self, STORE};

/// How much of a name the kernel keeps.
const ROOM: usize = 15;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Program {
    /// What people call it, such as "firefox".
    pub name: String,
    /// Programs with the same family are shown as one. Those of a browser or a desktop live in a folder of their own,
    /// and are called like their package.
    pub family: Arc<str>,
    /// The folder in the store that it comes from.
    pub package: Option<String>,
    /// What runs it, if it cannot run by itself.
    pub language: Option<String>,
}

impl Program {
    pub fn of_kernel(name: &str) -> Self {
        Self { name: name.into(), family: "kernel".into(), ..Self::default() }
    }

    /// `name` is what the kernel calls the process, and `file` what it runs. Only the owner may know that. The first
    /// argument is what the program was called when it started, and can be anything.
    pub fn of(name: &str, file: Option<&str>, arguments: &[&str]) -> Self {
        let first = arguments.first().copied().unwrap_or_default();
        let place = file.unwrap_or(first);
        if let Some(name) = for_windows(first) {
            return Self { family: name.as_str().into(), name, package: package(place), language: None };
        }
        // Many programs give themselves other names, and one file can be many programs. So the name that the kernel has
        // only counts if it is one of these two.
        let full = [file.map(file_name), Some(file_name(first)).filter(|name| !name.is_empty())];
        let known = full.iter().flatten().find(|full| is_same(name, full)).or(full.iter().flatten().next());
        let name = bare(known.unwrap_or(&name));
        if is_language(name) {
            let script = script(arguments);
            let title = script.map_or(name.to_string(), script_name);
            let package = script.and_then(package).or_else(|| package(place));
            return Self { family: title.as_str().into(), name: title, package, language: Some(name.into()) };
        }
        let family = file.and_then(family).unwrap_or(name).into();
        Self { name: name.into(), family, package: package(place), language: None }
    }

    /// Only the language is known, and not what it runs. Its parent may know more.
    pub fn is_nameless(&self) -> bool {
        self.language.as_ref() == Some(&self.name)
    }

    /// Name and version of the package, such as "firefox-unwrapped" and "151.0.2".
    // The page that shows this follows.
    #[allow(dead_code)]
    pub fn version(&self) -> Option<(&str, &str)> {
        self.package.as_deref().map(store::split_name)
    }
}

/// What to call one process among others of the same program: what it is for, if it says so.
pub fn title(name: &str, arguments: &[&str], program: &Program) -> String {
    // Everything that is built on Chromium says it like this.
    let role = arguments.iter().find_map(|argument| argument.strip_prefix("--type="));
    let is_own = !is_same(name, &program.name) && !is_language(name) && for_windows(&program.name).is_none();
    role.unwrap_or(if is_own { bare(name) } else { &program.name }).into()
}

/// Splits what is in `/proc/<pid>/cmdline`.
pub fn arguments(line: &str) -> Vec<&str> {
    let line = line.trim_end_matches('\0');
    // Programs that change this line put everything into one piece.
    if line.contains('\0') || !line.contains(" -") { line.split('\0') } else { line.split(' ') }.collect()
}

/// The part of a path that is the package, if it is in the store.
pub fn package(path: &str) -> Option<String> {
    let name = path.strip_prefix(STORE)?.split('/').next()?;
    // A hash and a dash come first.
    (name.len() > 33).then(|| format!("{STORE}{name}"))
}

/// Folders called "bin" have programs that do not belong together.
fn family(file: &str) -> Option<&str> {
    let is_own = !matches!(Path::new(file).parent()?.file_name()?.to_str()?, "bin" | "sbin");
    (is_own && package(file).is_some()).then(|| unwrapped(store::split_name(file).0))
}

fn file_name(path: &str) -> &str {
    // Programs write their own titles, such as "nginx: worker process" and "sshd-session: demo@pts/0".
    let path = path.split(": ").next().unwrap_or(path).trim_end_matches(':');
    // A shell that somebody logged in with starts with a dash.
    path.rsplit('/').next().unwrap_or(path).trim_start_matches('-')
}

fn is_same(short: &str, full: &str) -> bool {
    let (is_cut, short, full) = (short.len() >= ROOM, bare(short), bare(full));
    short == full || is_cut && full.starts_with(short.trim_end_matches('-'))
}

/// ".firefox-wrapped" → "firefox". Nixpkgs renames programs like that if they need help to start.
fn bare(name: &str) -> &str {
    let Some(rest) = name.strip_prefix('.') else { return unwrapped(name) };
    match rest.rsplit_once("-w") {
        // The end can be cut off, and programs that need help twice have a line there.
        Some((start, end)) if "rapped".starts_with(end.trim_end_matches('_')) => start,
        _ => rest,
    }
}

fn unwrapped(name: &str) -> &str {
    name.strip_suffix("-unwrapped").unwrap_or(name)
}

/// "Z:\games\Game.exe" → "Game.exe"
fn for_windows(path: &str) -> Option<String> {
    let name = path.rsplit(['\\', '/']).next()?;
    name.to_lowercase().strip_suffix(".exe").is_some_and(|name| !name.is_empty()).then(|| name.into())
}

fn is_language(name: &str) -> bool {
    let name = name.trim_end_matches(|letter: char| letter.is_ascii_digit() || letter == '.');
    ["bash", "bun", "dash", "deno", "electron", "fish", "gjs", "java", "lua", "node", "perl", "php"]
        .contains(&name)
        || ["python", "ruby", "sh", "zsh"].contains(&name)
}

/// The argument that says what a language runs.
fn script<'a>(arguments: &[&'a str]) -> Option<&'a str> {
    let mut rest = arguments.iter().skip(1).copied();
    while let Some(argument) = rest.next() {
        match argument {
            // The program itself follows, and that has no name.
            "-c" | "-e" | "--eval" => return None,
            "-m" | "-jar" => return rest.next(),
            // These take the next one with them.
            "-r" | "--require" | "--import" | "-W" | "-X" | "-cp" | "-classpath" | "--rcfile" => {
                rest.next();
            }
            _ if argument.starts_with('-') || argument.is_empty() => {
                // Electron tells this to its own processes.
                if let Some(path) = argument.strip_prefix("--app-path=") {
                    return Some(path);
                }
            }
            _ => return Some(argument),
        }
    }
    None
}

fn script_name(path: &str) -> String {
    let short = |name: &str| {
        let ends = [".py", ".js", ".mjs", ".cjs", ".ts", ".sh", ".fish", ".pl", ".rb", ".jar", ".asar"];
        bare(ends.iter().find_map(|end| name.strip_suffix(end)).unwrap_or(name)).to_string()
    };
    // Every second program has a file or a folder with one of these names.
    let says_something = |name: &String| {
        let common = ["__main__", "app", "bin", "cli", "dist", "index", "lib", "main", "resources", "server"];
        !["", "/", ".", ".."].contains(&&**name) && !common.contains(&&**name)
    };
    let name = short(file_name(path));
    if says_something(&name) {
        return name;
    }
    if package(path).is_some() {
        return unwrapped(store::split_name(path).0).into();
    }
    let folders = Path::new(path).iter().rev().skip(1).filter_map(|folder| folder.to_str());
    folders.map(short).find(says_something).unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "/nix/store/00qyr7b83jxs7chgnazgzlncj36812jr";

    /// Name, family, and package without its folder and hash.
    fn seen(name: &str, file: Option<&str>, line: &str) -> (String, String, String) {
        let (file, line) = (file.map(|file| file.replace("#", HASH)), line.replace("#", HASH));
        let program = Program::of(name, file.as_deref(), &arguments(&line));
        let package =
            program.package.as_deref().map(|package| package.strip_prefix(HASH).unwrap()[1..].into());
        (program.name, program.family.to_string(), package.unwrap_or_default())
    }

    fn is(name: &str, family: &str, package: &str) -> (String, String, String) {
        (name.into(), family.into(), package.into())
    }

    #[test]
    fn names_that_were_cut_or_changed() {
        let firefox = Some("#-firefox-unwrapped-151.0.2/lib/firefox/firefox");
        let line = "#-firefox-unwrapped-151.0.2/lib/firefox/firefox\0-contentproc\0-isForBrowser\0";
        let wanted = is("firefox", "firefox", "firefox-unwrapped-151.0.2");
        assert_eq!(seen("firefox", firefox, "/run/current-system/sw/bin/firefox\0"), wanted);
        assert_eq!(seen("Isolated Web Co", firefox, line), wanted);
        // A program of the same browser with another name.
        let helper = Some("#-firefox-unwrapped-151.0.2/lib/firefox/crashhelper");
        let wanted = is("crashhelper", "firefox", "firefox-unwrapped-151.0.2");
        assert_eq!(seen("crashhelper", helper, "crashhelper\0"), wanted);

        let settings = Some("#-systemsettings-6.5.2/bin/.systemsettings-wrapped");
        let wanted = is("systemsettings", "systemsettings", "systemsettings-6.5.2");
        assert_eq!(seen(".systemsettings", settings, "systemsettings\0"), wanted);
        assert_eq!(seen(".systemsettings", None, "#-systemsettings-6.5.2/bin/systemsettings\0"), wanted);
        assert_eq!(bare(".blueman-applet-wrapped_"), "blueman-applet");
        assert_eq!(
            (bare(".foo-wrap"), bare(".foo-web"), bare("foo-wrapped")),
            ("foo", "foo-web", "foo-wrapped")
        );

        // One file that is a hundred programs.
        let sleep = seen("sleep", Some("#-coreutils-9.9/bin/coreutils"), "sleep\x001\0");
        assert_eq!(sleep, is("sleep", "sleep", "coreutils-9.9"));
    }

    #[test]
    fn single_processes_have_titles() {
        let title = |name: &str, line: &str| {
            let arguments = arguments(line);
            title(name, &arguments, &Program::of(name, Some("/opt/browser/chromium-browser"), &arguments))
        };
        assert_eq!(title("chromium-browse", "chromium-browser\0"), "chromium-browser");
        assert_eq!(title("chromium-browse", "chromium-browser --type=renderer --x=1"), "renderer");
        assert_eq!(title("Isolated Web Co", "chromium-browser\0"), "Isolated Web Co");
        assert_eq!(title("python3", "python3\0/bin/thing.py\0"), "thing");
    }

    #[test]
    fn processes_of_others() {
        let line = "#-systemd-259/lib/systemd/systemd-journald\0";
        let wanted = is("systemd-journald", "systemd-journald", "systemd-259");
        assert_eq!(seen("systemd-journal", None, line), wanted);
        assert_eq!(seen("nginx", None, "nginx: worker process\0"), is("nginx", "nginx", ""));
        assert_eq!(seen("sshd-session", None, "sshd-session: demo@pts/0\0").0, "sshd-session");
        assert_eq!(seen("chrome", None, "/opt/chrome/chrome --type=renderer --lang=en\0").0, "chrome");
        assert_eq!(seen("(sd-pam)", None, "(sd-pam)\0").0, "(sd-pam)");
        assert_eq!(seen("nobody", None, ""), is("nobody", "nobody", ""));
        // Without the right to look, a wrong path stays wrong. But nothing else is made up.
        assert_eq!(seen("x", None, "/nix/store/short\0"), is("short", "short", ""));
    }

    #[test]
    fn scripts_have_names() {
        let python = Some("#-python3-3.13.9/bin/python3.13");
        let line = "#-python3-3.13.9/bin/python3.13\0-u\0#-blueman-2.4/bin/.blueman-applet-wrapped\0";
        assert_eq!(
            seen(".blueman-applet", python, line),
            is("blueman-applet", "blueman-applet", "blueman-2.4")
        );
        let own = seen("python3", python, "python3\0-W\0ignore\0/home/demo/notes/main.py\0--fast\0");
        assert_eq!(own, is("notes", "notes", "python3-3.13.9"));
        assert_eq!(seen("python3", python, "python3\0-m\0http.server\0").0, "http.server");
        let node = Some("#-nodejs-24.1/bin/node");
        assert_eq!(seen("MainThread", node, "node\0/home/demo/site/dist/index.js\0").0, "site");
        assert_eq!(seen("npm run dev", node, "npm run dev\0").0, "npm run dev");
        let electron = Some("#-electron-39.1/libexec/electron/electron");
        let line =
            "#-electron-39.1/libexec/electron/electron\0#-vesktop-1.6/opt/Vesktop/resources/app.asar\0";
        assert_eq!(seen("electron", electron, line), is("vesktop", "vesktop", "vesktop-1.6"));

        let nameless = |line: &str| Program::of("electron", electron, &arguments(line)).is_nameless();
        assert!(nameless("electron --type=gpu-process") && !nameless(line));
        assert!(Program::of("bash", None, &["-bash"]).is_nameless());
        assert!(Program::of("bash", None, &["bash", "-c", "sleep 1; true"]).is_nameless());
        assert_eq!(Program::of("bash", None, &["bash", "./build.sh"]).name, "build");
    }

    #[test]
    fn programs_for_windows() {
        let wine = Some("#-wine-10.0/bin/wine64-preloader");
        let game = seen("Cyberpunk2077.e", wine, "Z:\\games\\bin\\x64\\Cyberpunk2077.exe\0-launch\0");
        assert_eq!(game, is("Cyberpunk2077.exe", "Cyberpunk2077.exe", "wine-10.0"));
        assert_eq!(seen("services.exe", wine, "C:\\windows\\system32\\services.exe\0").0, "services.exe");
        assert_eq!(for_windows(".exe"), None);
    }
}
