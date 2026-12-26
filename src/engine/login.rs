//! Who may talk to the server of a repository, and signing in to GitHub. A token is never seen here: `gh` gets it, keeps
//! it and gives it to Git.

#[cfg(test)]
use std::path::Path;
use std::{ffi::OsString, process::Command, time::Duration};

use anyhow::{Result, bail};

use super::{
    dots::Repo,
    explain::{ASK_FOR_HELP, Problem},
    live::Live,
    recorder::Log,
    redact, run,
};
use crate::util::Cancel;

const GITHUB: &str = "github.com";
/// How long a server may think about an answer.
const PATIENCE: Duration = Duration::from_secs(20);

pub const ASK: &str = "Ask";
pub const WAIT: &str = "Wait";
pub const CHECK: &str = "Check";
pub const STEPS: [(&str, &str); 3] = [(ASK, "search"), (WAIT, "clock"), (CHECK, "check")];

/// How a repository is reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// With a login.
    Https,
    /// With a key.
    Ssh,
    /// It is a folder on this computer or on a drive.
    Folder,
    Other,
}

/// Where the repository comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub way: Way,
    pub host: String,
    /// "owner/name", or the path of a folder.
    pub name: String,
}

/// What the server says to somebody who wants to read the repository.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Welcome,
    /// There is no login, or it is not good any more.
    SignedOut,
    /// The login is good, but not for this repository. Or it does not exist.
    NotShown,
    /// Reading is allowed, but not sending.
    ReadOnly,
    /// Nobody has said yet that this is the right server.
    Stranger,
    Offline,
    Other(String),
}

/// Words of Git, and what they mean. The first one that fits counts.
const WORDS: &[(&[&str], Answer)] = &[
    (
        &[
            "Could not resolve host",
            "Failed to connect",
            "Couldn't connect to server",
            "Network is unreachable",
            "No route to host",
            "Connection timed out",
            "Connection refused",
            "Temporary failure in name resolution",
            "Operation too slow",
            "Could not connect to server",
        ],
        Answer::Offline,
    ),
    (&["Host key verification failed", "REMOTE HOST IDENTIFICATION HAS CHANGED"], Answer::Stranger),
    (&["returned error: 403", " denied to ", "marked as read only"], Answer::ReadOnly),
    (
        &[
            "could not read Username",
            "could not read Password",
            "Authentication failed",
            "Permission denied (",
        ],
        Answer::SignedOut,
    ),
    (
        &["Repository not found", "does not appear to be a git repository", "' not found", "does not exist"],
        Answer::NotShown,
    ),
];

impl Answer {
    pub fn of(said: &str) -> Self {
        let is_it = |(words, _): &&(&[&str], _)| words.iter().any(|word| said.contains(word));
        match WORDS.iter().find(is_it) {
            Some((_, answer)) => answer.clone(),
            None => Self::Other(redact::secrets(said.trim())),
        }
    }
}

impl Server {
    pub fn of(repo: &Repo) -> Option<Self> {
        Self::read(&repo.line(&["remote", "get-url", "origin"]).ok()?)
    }

    /// Takes an address apart. A login that stands in it is left out.
    fn read(address: &str) -> Option<Self> {
        let folder = || Self {
            way: Way::Folder,
            host: String::new(),
            name: address.trim_start_matches("file://").into(),
        };
        let (way, rest) = match address.split_once("://") {
            Some(("https" | "http", rest)) => (Way::Https, rest),
            Some(("ssh" | "git+ssh", rest)) => (Way::Ssh, rest),
            Some(("file", _)) => return Some(folder()),
            Some((_, rest)) => (Way::Other, rest),
            // `git@example.org:owner/name`. A colon behind a slash belongs to a path.
            None if address.split('/').next().is_some_and(|start| start.contains(':')) => (Way::Ssh, address),
            None => return (!address.is_empty()).then(folder),
        };
        let (place, name) = rest.split_once(if address.contains("://") { '/' } else { ':' })?;
        let host = place.rsplit('@').next()?;
        let host = host
            .rsplit_once(':')
            .filter(|(_, port)| port.parse::<u16>().is_ok())
            .map_or(host, |(host, _)| host);
        let name = name.trim_matches('/').trim_end_matches(".git");
        Some(Self { way, host: host.to_lowercase(), name: name.into() })
    }

    /// Whether `sign_in` can help. If not, `advice` says what does.
    pub fn is_for_gh(&self) -> bool {
        self.way == Way::Https && self.host == GITHUB
    }

    /// Whether signing in, perhaps with another account, can help after such an answer.
    pub fn lets_in_after(&self, answer: &Answer) -> bool {
        self.is_for_gh() && matches!(answer, Answer::SignedOut | Answer::NotShown | Answer::ReadOnly)
    }

    /// Asks whether the repository may be read. That takes as long as the network needs.
    pub fn ask(repo: &Repo) -> Answer {
        let command = repo.command(&["ls-remote", "--quiet", "origin", "HEAD"]);
        match run::output_within(command, PATIENCE) {
            Ok(output) if output.status.success() => Answer::Welcome,
            Ok(output) => Answer::of(&String::from_utf8_lossy(&output.stderr)),
            Err(_) => Answer::Offline,
        }
    }

    /// What to do after such an answer.
    pub fn advice(&self, answer: &Answer) -> Problem {
        let (host, name) = (&self.host, &self.name);
        let is_folder = self.way == Way::Folder;
        match answer {
            Answer::Welcome => Problem::new("The server answers", ""),
            Answer::Offline => Problem::new(
                format!("There is no connection to {host}"),
                "Try again when you are online. What you change here waits.",
            )
            .because("Either the internet cannot be reached, or this server has trouble."),
            Answer::SignedOut if self.is_for_gh() => Problem::new(
                "You are not signed in to GitHub",
                "Sign in once. Pull and private sources use the same login.",
            )
            .because("Only people whom GitHub knows can read and change this repository.")
            .after_change(),
            Answer::SignedOut if self.way == Way::Ssh => Problem::new(
                format!("{host} does not know the key of this computer"),
                format!(
                    "If the key has a password, unlock it with “ssh-add”. If there is none, make one with “ssh-keygen” \
                     and add the file that ends with “.pub” to your account on {host}."
                ),
            )
            .because("The repository is reached with an SSH key, and none was accepted.")
            .after_change(),
            Answer::SignedOut => Problem::new(
                format!("{host} wants a login"),
                format!("Set up a “credential.helper” for Git that knows the login for {host}."),
            )
            .because("Git has none, and Nix Manager can only sign in to GitHub.")
            .after_change(),
            Answer::NotShown if is_folder => Problem::new(
                format!("There is no repository in {name}"),
                "If it is on a drive or on another computer, connect that and try again.",
            )
            .because("That is where the other computers send their changes to."),
            Answer::NotShown => Problem::new(
                format!("{host} does not show “{name}”"),
                "Sign in with the account that may see it.",
            )
            .because("Either it does not exist any more, or this login may not see it.")
            .after_change(),
            Answer::ReadOnly => Problem::new(
                format!("You may read “{name}”, but not change it"),
                "Ask whoever owns it, or sign in with the account that may.",
            )
            .because("The server knows this login, but does not take anything from it.")
            .after_change(),
            Answer::Stranger => Problem::new(
                format!("This computer does not know {host} yet"),
                format!(
                    "Run “ssh {host}” in a terminal once and compare what it shows with what {host} says about its keys."
                ),
            )
            .because("SSH connects only to servers that somebody has allowed once.")
            .after_change(),
            Answer::Other(said) => {
                let known = Problem::known(said, None);
                let other = || Problem::new("The server did not want that", ASK_FOR_HELP);
                known.unwrap_or_else(|| other().because("Its answer stands below.")).showing(said.clone())
            }
        }
    }
}

/// What somebody has to do on the page of GitHub.
#[derive(Clone, Debug, PartialEq)]
pub struct Invitation {
    /// "WDJB-MJHT". It is good for a quarter of an hour, and only once.
    pub code: String,
    pub address: String,
}

/// The command `gh`, which speaks for the user at GitHub.
pub struct GitHub(OsString);

impl Default for GitHub {
    fn default() -> Self {
        Self("gh".into())
    }
}

impl GitHub {
    #[cfg(test)]
    fn at(program: &Path) -> Self {
        Self(program.into())
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(&self.0);
        run::clean(&mut command);
        // With a token in the environment, `gh` would neither keep a new one nor say who is really signed in.
        command.env_remove("GH_TOKEN").env_remove("GITHUB_TOKEN");
        command.args(arguments).env("GH_PROMPT_DISABLED", "1").env("GH_NO_UPDATE_NOTIFIER", "1");
        command
    }

    pub fn is_installed(&self) -> bool {
        run::output(self.command(&["--version"]), b"").is_ok_and(|output| output.status.success())
    }

    /// The name of the account that is signed in, without asking GitHub.
    pub fn account(&self) -> Option<String> {
        let name = run::read(self.command(&["config", "get", "--host", GITHUB, "user"])).ok()?;
        Some(name.trim().to_string()).filter(|name| !name.is_empty())
    }

    /// Whether nobody else can read a repository. GitHub is asked for that.
    pub fn is_private(&self, server: &Server) -> Option<bool> {
        let about = ["repo", "view", &server.name, "--json", "isPrivate", "--jq", ".isPrivate"];
        run::read_within(self.command(&about), PATIENCE).ok()?.trim().parse().ok()
    }

    /// Signs in. `invite` gets what has to be shown until the person has entered the code on the page of GitHub. The
    /// result is the name of the account.
    pub fn sign_in(&self, live: &Live, cancel: &Cancel, invite: impl FnOnce(Invitation)) -> Result<String> {
        live.step(ASK, "Asking GitHub for a code");
        if !self.is_installed() {
            return Err(Problem::new(
                "The command “gh” is missing",
                "Add “gh” to your programs, build the system, and try again.",
            )
            .because("It is the program of GitHub for signing in.")
            .after_change()
            .into());
        }
        let command =
            self.command(&["auth", "login", "--hostname", GITHUB, "--git-protocol", "https", "--web"]);
        // The code opens a door for a while, so what `gh` says is written down without it.
        live.log.command(&command);
        let (mut invite, mut code, mut account, mut said) = (Some(invite), None, None, String::new());
        let outcome = run::follow(command, &Log::default(), cancel, |line| {
            if let Some((start, found)) = line.split_once("one-time code: ") {
                code = Some(found.trim().to_string());
                live.log.line(&format!("{start}one-time code: [removed]"));
                return;
            }
            live.log.line(line);
            said += &format!("{line}\n");
            if let Some((_, address)) = line.split_once("in your web browser: ")
                && let (Some(code), Some(invite)) = (code.take(), invite.take())
            {
                invite(Invitation { code, address: address.trim().into() });
                live.step(WAIT, "Waiting for GitHub");
            }
            account =
                line.split_once("Logged in as ").map(|(_, name)| name.trim().to_string()).or(account.take());
        })?;
        if !outcome.is_ok() {
            return Err(refusal(&said).into());
        }
        let Some(account) = account.or_else(|| self.account()) else {
            bail!("GitHub did not say who is signed in now");
        };
        // The record does not need the name.
        live.result("Signed in");
        Ok(account)
    }

    /// Signs in for one repository, and looks whether it can be read then.
    pub fn sign_in_for(
        &self,
        repo: &Repo,
        live: &Live,
        cancel: &Cancel,
        invite: impl FnOnce(Invitation),
    ) -> Result<String> {
        let server = Server::of(repo).filter(|server| server.way != Way::Folder);
        let Some(server) = server else { bail!("The repository has no server to sign in to") };
        if !server.is_for_gh() {
            return Err(server.advice(&Answer::SignedOut).into());
        }
        let account = self.sign_in(live, cancel, invite)?;
        live.step(CHECK, "Looking whether the repository answers");
        match Server::ask(repo) {
            Answer::Welcome => Ok(account),
            Answer::SignedOut => Err(Problem::new(
                "You are signed in, but Git does not know about it",
                "Tell Git to ask. In a configuration for NixOS, that is the option \
                 “programs.git.config.credential.\"https://github.com\".helper” with the value \
                 “!gh auth git-credential”.",
            )
            .because("The login is kept by “gh”, and nobody has told Git to ask there.")
            .after_change()
            .into()),
            answer => Err(server.advice(&answer).into()),
        }
    }
}

/// Why `gh` did not sign in.
fn refusal(said: &str) -> Problem {
    let has = |words: &[&str]| words.iter().any(|word| said.contains(word));
    if has(&["expired"]) {
        return Problem::new("The code is not good any more", "Try again to get a new one.")
            .because("It lasts for a quarter of an hour.");
    }
    if has(&["access_denied", "access denied", "user canceled"]) {
        return Problem::new("GitHub was told no", "Try again and allow it there.")
            .because("Somebody has refused this on the page of GitHub.");
    }
    if has(&["error connecting to", "dial tcp", "no such host", "i/o timeout"]) {
        return Server { way: Way::Https, host: GITHUB.into(), name: String::new() }.advice(&Answer::Offline);
    }
    Problem::new("GitHub did not sign you in", ASK_FOR_HELP)
        .because("What it said stands below.")
        .showing(said.trim())
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt, time::Instant};

    use super::*;
    use crate::{
        engine::{
            changed::Changed,
            history::{End, History, Subject, Task},
            recorder::{Ending, Recorder},
        },
        util::Scratch,
    };

    #[test]
    fn addresses_are_taken_apart() {
        for (address, way, host, name) in [
            ("https://github.com/demo/dots.git", Way::Https, "github.com", "demo/dots"),
            ("https://demo:ghp_abc@GitHub.com:443/demo/dots/", Way::Https, "github.com", "demo/dots"),
            ("git@example.org:demo/dots.git", Way::Ssh, "example.org", "demo/dots"),
            ("ssh://git@example.org:2222/demo/dots", Way::Ssh, "example.org", "demo/dots"),
            ("git://example.org/dots", Way::Other, "example.org", "dots"),
            ("/srv/dots.git", Way::Folder, "", "/srv/dots.git"),
            ("../a:b.git", Way::Folder, "", "../a:b.git"),
            ("file:///srv/dots.git", Way::Folder, "", "/srv/dots.git"),
        ] {
            assert_eq!(
                Server::read(address),
                Some(Server { way, host: host.into(), name: name.into() }),
                "{address}"
            );
        }
        assert_eq!(Server::read(""), None);
    }

    #[test]
    fn answers_of_servers() {
        for (said, answer) in [
            ("fatal: unable to access 'x': Could not resolve host: github.com", Answer::Offline),
            (
                "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
                Answer::SignedOut,
            ),
            (
                "remote: Invalid username or token.\nfatal: Authentication failed for 'https://x'",
                Answer::SignedOut,
            ),
            (
                "git@github.com: Permission denied (publickey).\nfatal: Could not read from remote",
                Answer::SignedOut,
            ),
            ("remote: Repository not found.\nfatal: repository 'https://x/' not found", Answer::NotShown),
            (
                "remote: Permission to a/b.git denied to demo.\nfatal: The requested URL returned error: 403",
                Answer::ReadOnly,
            ),
            (
                "Host key verification failed.\nfatal: Could not read from remote repository.",
                Answer::Stranger,
            ),
            (
                "fatal: at https://demo:abc@example.org",
                Answer::Other("fatal: at https://[removed]@example.org".into()),
            ),
        ] {
            assert_eq!(Answer::of(said), answer);
            for address in
                ["https://github.com/a/b", "https://example.org/a/b", "git@example.org:a/b", "/srv/a"]
            {
                let advice = Server::read(address).unwrap().advice(&answer);
                assert!(!format!("{advice:?}").contains("abc"), "{advice:?}");
                assert!([&advice.title, &advice.reason, &advice.advice].iter().all(|text| !text.is_empty()));
            }
        }
    }

    /// A `gh` that does what the script says when somebody signs in.
    fn github(name: &str, script: &str) -> (Scratch, GitHub) {
        let folder = Scratch::new(&format!("login-{name}"));
        let program = folder.0.join("gh");
        let script = format!(
            "#!/bin/sh\ncd '{}'\ncase \"$*\" in\n--version) exit 0;;\n'config get --host github.com user') cat user;;\n\
             'repo view demo/dots --json isPrivate --jq .isPrivate') echo true;;\n\
             'auth login --hostname github.com --git-protocol https --web')\n[ -z \"$GH_TOKEN\" ] || exit 9\n{script};;\n\
             *) echo \"what is $*\" >&2; exit 8;;\nesac\n",
            folder.0.display()
        );
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        (folder, GitHub::at(&program))
    }

    const CODE: &str = "echo '! First copy your one-time code: WDJB-MJHT' >&2\n\
        echo 'Open this URL to continue in your web browser: https://github.com/login/device' >&2\n";

    #[test]
    fn signing_in_shows_the_code_and_leaves_no_trace_of_it() {
        let script = format!(
            "{CODE}while [ ! -e entered ]; do sleep 0.02; done\necho demo > user\n\
             printf '✓ Authentication complete.\\n- gh config set -h github.com git_protocol https\\n\
             ✓ Configured git protocol\\n✓ Logged in as demo\\n' >&2"
        );
        let (folder, github) = github("works", &script);
        assert_eq!(github.account(), None);
        let live = Live::new(&STEPS);
        let history = History::at(folder.0.join("history"));
        let recorder = Recorder::start(history.clone(), 30, Subject::new("Signing in", Task::SignIn), &live);
        let mut shown = None;
        let account = github
            .sign_in(&live, &Cancel::default(), |invitation| {
                shown = Some(invitation);
                fs::write(folder.0.join("entered"), "").unwrap();
            })
            .unwrap();
        assert_eq!((&*account, github.account()), ("demo", Some("demo".into())));
        let address = "https://github.com/login/device".to_string();
        assert_eq!(shown, Some(Invitation { code: "WDJB-MJHT".into(), address }));
        let server = Server::read("https://github.com/demo/dots.git").unwrap();
        assert_eq!(github.is_private(&server), Some(true));

        live.finish(true);
        let ending = Ending {
            end: End::Worked,
            text: String::new(),
            is_bad: false,
            problem: None,
            changed: Changed::Nothing,
            is_seen: true,
        };
        recorder.end(ending).recv_blocking().unwrap();
        for file in fs::read_dir(folder.0.join("history/1")).unwrap() {
            let text = fs::read_to_string(file.unwrap().path()).unwrap();
            assert!(!text.contains("WDJB"), "{text}");
        }
        assert!(
            history.log(1).contains("one-time code: [removed]")
                && history.log(1).contains("Logged in as demo")
        );
    }

    #[test]
    fn signing_in_can_be_stopped() {
        let (_folder, github) = github("stopped", &format!("{CODE}sleep 20"));
        let (start, cancel) = (Instant::now(), Cancel::default());
        let result = github.sign_in(&Live::new(&STEPS), &cancel, |_| cancel.cancel());
        assert!(result.unwrap_err().is::<crate::util::Cancelled>());
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn reasons_for_not_being_signed_in() {
        let failed = |name: &str, script: &str| {
            let (_folder, github) = github(name, script);
            let error = github.sign_in(&Live::new(&STEPS), &Cancel::default(), |_| {}).unwrap_err();
            Problem::of(&error).title
        };
        let expired = format!(
            "{CODE}echo 'failed to authenticate via web browser: This device_code has expired. (expired_token)' >&2; exit 1"
        );
        assert_eq!(failed("expired", &expired), "The code is not good any more");
        let refused = format!(
            "{CODE}echo 'failed to authenticate via web browser: access denied. (access_denied)' >&2; exit 1"
        );
        assert_eq!(failed("refused", &refused), "GitHub was told no");
        assert_eq!(
            failed("offline", "echo 'error connecting to github.com' >&2; exit 1"),
            "There is no connection to github.com"
        );
        assert_eq!(failed("silent", "exit 1"), "GitHub did not sign you in");
        let missing =
            GitHub::at(Path::new("/nowhere/gh")).sign_in(&Live::new(&STEPS), &Cancel::default(), |_| {});
        assert_eq!(Problem::of(&missing.unwrap_err()).title, "The command “gh” is missing");
    }

    #[test]
    fn only_github_can_be_signed_in_to() {
        let (folder, github) = github("other", CODE);
        run::read(run::git(&folder.0, &["init", "--quiet"])).unwrap();
        let repo = Repo::at(folder.0.clone());
        let title = || {
            let result = github.sign_in_for(&repo, &Live::new(&STEPS), &Cancel::default(), |_| {});
            Problem::of(&result.unwrap_err()).title
        };
        assert_eq!(title(), "The repository has no server to sign in to");
        for (address, expected) in [
            ("git@example.org:demo/dots.git", "example.org does not know the key of this computer"),
            ("https://example.org/demo/dots.git", "example.org wants a login"),
        ] {
            run::read(repo.command(&["config", "remote.origin.url", address])).unwrap();
            assert_eq!(title(), expected);
        }
    }
}
