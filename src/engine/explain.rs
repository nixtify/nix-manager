//! Says what went wrong in a way that helps. Nix is thorough about that, but the one line that matters is hard to find.
//! What there is to say about it stands in `reasons.rs`.

use std::{
    collections::{BTreeSet, VecDeque},
    fmt,
    panic::{AssertUnwindSafe, catch_unwind},
};

use anyhow::Result;

use serde::{Deserialize, Serialize};

use super::{
    ahead::Doubt,
    blame,
    known::{self, Known},
    lock::Input,
    reasons, redact,
    rules::{self, Facts, Rule, find, fits, value},
    run,
    without::Culprit,
};

/// Something that went wrong: what, why, what to do about it, and the lines that show it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Problem {
    pub title: String,
    pub reason: String,
    pub advice: Box<str>,
    pub excerpt: Box<str>,
    pub again: Again,
    /// The source that most likely brought it. The others can be updated without this one.
    pub source: Option<Box<str>>,
    /// The programs of the lists that it comes from. Everything else can go on without them.
    pub programs: Box<[Culprit]>,
}

/// What a failure leaves behind for those who look for the programs that brought it. It is empty if no program did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clues {
    /// The recipes that could not be built.
    pub recipes: Vec<String>,
    /// What Nix said, with its way there.
    pub message: String,
    /// What the reason says about others that wait. Whoever knows their names knows more.
    pub waiting: String,
}

/// Whether it makes sense to try the same thing once more.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Again {
    /// It can work the next time, although nobody has changed anything.
    #[default]
    Helps,
    /// It ends in the same way until somebody has changed something.
    AfterChange,
    /// The program was not sure whether to go on. The next try goes on in spite of that.
    Despite(Doubt),
}

impl fmt::Display for Problem {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str(&self.title)
    }
}

impl std::error::Error for Problem {}

impl Problem {
    pub fn new(title: impl Into<String>, advice: impl Into<Box<str>>) -> Self {
        Self { title: title.into(), advice: advice.into(), ..Self::default() }
    }

    pub fn because(mut self, reason: impl Into<String>) -> Self {
        self.reason = reason.into();
        self
    }

    pub fn showing(mut self, excerpt: impl Into<Box<str>>) -> Self {
        self.excerpt = excerpt.into();
        self
    }

    pub fn after_change(mut self) -> Self {
        self.again = Again::AfterChange;
        self
    }

    /// The same with other texts, for example without what is private.
    pub fn with_texts(self, change: impl Fn(&str) -> String) -> Self {
        Self {
            title: change(&self.title),
            reason: change(&self.reason),
            advice: change(&self.advice).into(),
            excerpt: change(&self.excerpt).into(),
            ..self
        }
    }

    /// Any error as something that can be shown.
    pub fn of(error: &anyhow::Error) -> Self {
        if let Some(problem) = error.downcast_ref::<Self>() {
            return problem.clone();
        }
        Self::known(&run::said(error), None).unwrap_or_else(|| {
            let chain: Vec<String> =
                error.chain().skip(1).map(|cause| known::sentence(&cause.to_string())).collect();
            let reason = if chain.is_empty() {
                "The program could not go on after this.".into()
            } else {
                chain.join(" ")
            };
            Self::new(known::capital(&error.to_string()), ASK_FOR_HELP).because(reason)
        })
    }

    /// What there is to say about a short message, for example of Git. `input` is the source that it is about.
    pub fn known(said: &str, input: Option<&str>) -> Option<Self> {
        let mut facts = Facts::default();
        if let Some(input) = input {
            facts.set("input", input);
        }
        let known = Known::here();
        let told = [reasons::COMPUTER, reasons::MESSAGES]
            .iter()
            .find_map(|rules| rules::first(rules, said, said, &facts, &known));
        told.map(|(_, problem)| problem)
    }

    /// Why it happened and what to do, for places that show one text.
    pub fn text(&self) -> String {
        [&*self.reason, &*self.advice]
            .iter()
            .filter(|text| !text.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Runs something and makes an error of it if it has a bug, so that nobody waits for it forever.
pub fn guarded<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|panic| {
        let words = panic.downcast_ref::<String>().map(String::as_str);
        let words = words.or_else(|| panic.downcast_ref::<&str>().copied()).unwrap_or_default();
        let advice =
            "Try again. If it happens every time, copy the report and send it to the makers of this program.";
        Err(Problem::new("This should not have happened", advice)
            .because("Nix Manager has a mistake here. It is not your configuration.")
            .showing(words)
            .into())
    })
}

/// The advice for everything that nobody can explain.
pub const ASK_FOR_HELP: &str = "Try again. If it happens every time, copy the report and ask for help.";

/// How many messages are kept, and how many of the last builds. Only a few builds end shortly before a failure.
const MESSAGES: usize = 200;
const BUILDS: usize = 24;
/// How many of the last lines of a build are shown.
const LINES: usize = 12;
/// Longer than this, a message is no title.
pub const TITLE: usize = 110;

/// Messages that only say that something else went wrong. The reason stands in another one, or there is none.
const FOLLOWERS: [&str; 7] = [
    "Reason: {count} dependency failed",
    "Reason: {count} dependencies failed",
    "dependencies of derivation '{path}' failed to build",
    "Build failed due to failed dependency",
    "some substitutes for the outputs of derivation '{path}' failed",
    "is required, but there is no substituter",
    "Reason: local builds are disabled",
];

/// How Nix and Lix name what they cannot build, for whatever reason.
const STUCK: [&str; 5] = [
    "Cannot build '{path}'",
    "builder for '{path}'",
    "fixed-output derivation '{path}'",
    "to build '{path}'",
    "building of '{path}'",
];

/// How Nix and Lix say that a build ended with an error.
const BROKEN: [&str; 2] =
    ["Cannot build '{path}'.\n{*}Reason: builder failed {how}", "builder for '{path}' failed {how}"];

/// The package that a message calls broken, and how its build ended.
pub fn broken(message: &str) -> Option<(String, String)> {
    let mut facts = Facts::default();
    BROKEN.iter().find_map(|pattern| find(pattern, message, &mut facts))?;
    let (path, how) = (facts.get("path")?, facts.get("how")?.trim_end_matches('.'));
    // Its build went well, but the result is missing.
    (!how.starts_with("to ")).then(|| (path.to_string(), how.to_string()))
}

/// Collects what a command says until it is clear that it failed.
#[derive(Default)]
pub struct Failure {
    messages: Vec<String>,
    warnings: Vec<String>,
    /// What other programs said that Nix has started, such as SSH.
    others: Vec<String>,
    builds: Vec<Build>,
    pub known: Known,
    /// The sources of the configuration, and which of them are new.
    pub inputs: Vec<Input>,
    pub updated: Vec<String>,
    /// How the command ended.
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

/// The end of a build.
#[derive(Default)]
pub struct Build {
    pub path: String,
    /// The part of the build that it was busy with, in the words of nixpkgs.
    pub phase: String,
    pub lines: VecDeque<String>,
}

impl Failure {
    /// An error. It can show a part of the configuration, and with it a password.
    pub fn say(&mut self, text: &str) {
        keep(&mut self.messages, redact::secrets(&plain(text)));
    }

    /// Something that did not stop the work, but can be the reason for what stops it later.
    pub fn warn(&mut self, text: &str) {
        let text = plain(text);
        // Every new try says the same again.
        let text =
            text.split("; retrying in ").next().unwrap_or(&text).trim_start_matches("warning: ").trim_end();
        if !self.warnings.iter().any(|known| known == text) {
            keep(&mut self.warnings, text.to_string());
        }
    }

    /// A line that is not from Nix.
    pub fn hear(&mut self, line: &str) {
        let line = plain(line);
        if line.starts_with("error:") { keep(&mut self.messages, line) } else { keep(&mut self.others, line) }
    }

    /// Servers with packages that did not answer. Nix goes on without them and builds what they have.
    pub fn silent_servers(&self) -> BTreeSet<String> {
        let server = |text: &String| {
            let address = text.strip_prefix("unable to download '")?.split_once('\'')?.0;
            let is_cache = address.ends_with("/nix-cache-info") || address.ends_with(".narinfo");
            is_cache.then(|| known::host(address).to_string())
        };
        self.warnings.iter().filter_map(server).collect()
    }

    /// What the configuration warns about, although it works.
    pub fn notes(&self) -> Vec<String> {
        let note = |text: &String| {
            let (_, note) = rules::first(reasons::NOTES, text, "", &Facts::default(), &self.known)?;
            Some(note.title)
        };
        self.warnings.iter().filter_map(note).collect()
    }

    pub fn remember_build(&mut self, build: Build) {
        if self.builds.len() == BUILDS {
            self.builds.remove(0);
        }
        self.builds.push(build);
    }

    pub fn explain(&self) -> Problem {
        self.explain_with_clues().0
    }

    /// The same, for somebody who can find out more.
    pub fn explain_with_clues(&self) -> (Problem, Clues) {
        let all = [&self.messages[..], &self.others[..]].concat().join("\n");
        self.by_signal()
            .or_else(|| Some(self.by_message(reasons::COMPUTER, &all)?.0))
            .map(|problem| (problem, Clues::default()))
            .or_else(|| self.by_build(&all))
            .or_else(|| self.by_message(reasons::MESSAGES, &all))
            .or_else(|| self.by_warning(&all))
            .or_else(|| self.by_message(reasons::LATE, &all))
            .unwrap_or_else(|| (self.in_words_of_nix(), self.clues()))
    }

    fn by_signal(&self) -> Option<Problem> {
        let signal = self.signal?;
        let name = signal_name(signal);
        Some(if signal == libc::SIGKILL {
            Problem::new("Nix was stopped by the system", "Close large programs, then try again.")
                .because(format!("It ended with signal {signal} ({name}). Most likely the memory was full."))
        } else {
            Problem::new("Nix was stopped", ASK_FOR_HELP)
                .because(format!("It ended with signal {signal} ({name})."))
        })
    }

    /// Messages that say something themselves.
    fn causes(&self) -> impl Iterator<Item = &String> {
        self.messages.iter().filter(|text| !FOLLOWERS.iter().any(|pattern| fits(pattern, text)))
    }

    fn clues(&self) -> Clues {
        let stuck = |text: &String| STUCK.iter().find_map(|pattern| value(pattern, cause(text).1));
        let mut recipes: Vec<String> = self.causes().filter_map(stuck).collect();
        // Nix does not say what took too long.
        if self.causes().any(|text| text.starts_with("error: timed out after")) {
            recipes.extend(self.builds.last().map(|build| build.path.clone()));
        }
        recipes.iter_mut().for_each(|path| path.truncate(path.trim_end_matches("^out").len()));
        recipes.retain(|path| path.ends_with(".drv"));
        let message = self.causes().next().cloned().unwrap_or_default();
        Clues { recipes, message, waiting: String::new() }
    }

    /// What is known before a rule has looked.
    fn facts(&self, trace: &str) -> Facts {
        let mut facts = Facts::default();
        find("while updating the flake input '{input}'", trace, &mut facts);
        if facts.get("input").is_none()
            && let Some(address) = value("while fetching the input '{address}'", trace)
            && let Some(input) = blame::at(&self.inputs, &address)
        {
            facts.set("input", input);
        }
        if let Some(near) = self.nearest(trace) {
            facts.set("near", near);
        }
        let stuck = || self.messages.iter().find_map(|text| value("Cannot build '{path}'", text));
        if let Some(path) = self.builds.last().map(|build| build.path.clone()).or_else(stuck) {
            facts.set("package", known::package(&path));
        }
        facts
    }

    /// The last file of the configuration that Nix names on the way to the mistake.
    fn nearest(&self, trace: &str) -> Option<String> {
        let words = trace.split([' ', '\n', '`', '\'', '"']).map(|word| word.trim_end_matches([':', ',']));
        let mut paths = words.filter(|word| word.contains(".nix") && self.known.is_own(word));
        paths.next_back().map(|path| path.split(".nix").next().unwrap_or(path).to_string() + ".nix")
    }

    fn by_message(&self, rules: &[Rule], all: &str) -> Option<(Problem, Clues)> {
        // Those that only follow say more than nothing, but not to every rule.
        let messages: Vec<&String> = if std::ptr::eq(rules, reasons::LATE) {
            self.messages.iter().collect()
        } else {
            self.causes().collect()
        };
        messages.into_iter().find_map(|message| {
            let (trace, cause) = cause(message);
            // Nix does not repeat what Git had to say about it.
            let git =
                if cause.contains("Failed to fetch git repository") { self.git() } else { String::new() };
            let whole = format!("{git}\n{cause}");
            let (rule, mut problem) =
                rules::first(rules, whole.trim(), all, &self.facts(trace), &self.known)?;
            if !git.is_empty() {
                problem.excerpt = self.known.text(&git).into();
            }
            Some(self.finish(rule, problem, cause, None))
        })
    }

    /// What Git said, without what it says every time. It repeats the rest, because Nix tries it more than once.
    fn git(&self) -> String {
        const HINTS: [&str; 2] =
            ["Please make sure you have the correct access rights", "and the repository exists."];
        let mut lines: Vec<&str> = Vec::new();
        for line in self.others.iter().map(|line| line.trim()) {
            if !line.is_empty() && !HINTS.contains(&line) && !lines.contains(&line) {
                lines.push(line);
            }
        }
        lines[lines.len().saturating_sub(LINES)..].join("\n")
    }

    /// A warning is only the reason if nothing else is.
    fn by_warning(&self, all: &str) -> Option<(Problem, Clues)> {
        if self.causes().next().is_some() {
            return None;
        }
        let facts = self.facts("");
        reasons::WARNINGS.iter().find_map(|rule| {
            let problem = self.warnings.iter().find_map(|text| rule.tell(text, all, &facts, &self.known))?;
            Some(self.finish(rule, problem, "", None))
        })
    }

    fn by_build(&self, all: &str) -> Option<(Problem, Clues)> {
        let failed: Vec<(&String, (String, String))> =
            self.messages.iter().filter_map(|text| Some((text, broken(cause(text).1)?))).collect();
        let (message, (path, how)) = failed.first()?;
        let build = self.builds.iter().rev().find(|build| build.path == *path);
        let lines: Vec<&str> =
            build.map(|build| build.lines.iter().map(String::as_str).collect()).unwrap_or_default();
        let phase = build.map(|build| build.phase.as_str()).unwrap_or_default();
        let (trace, _) = cause(message);

        let mut facts = self.facts(trace);
        let package = known::package(path);
        if package.contains(' ') {
            facts.set("versioned", &package);
        }
        if trace.contains("while evaluating") || trace.contains("while calling") {
            facts.set("asked", &package);
        }
        facts.set("package", package);
        facts.set("how", how);
        let text = format!("{how}\nphase: {phase}\n{}", lines.join("\n"));
        let (rule, problem) = rules::first(reasons::BUILDS, &text, all, &facts, &self.known)?;
        let (mut problem, mut clues) = self.finish(rule, problem, "", Some(path));
        if rule.shows_rest() {
            problem.excerpt = lines[lines.len().saturating_sub(LINES)..].join("\n").trim().into();
        }
        let mut others: Vec<String> = failed[1..].iter().map(|(_, (path, _))| known::package(path)).collect();
        others.dedup();
        if !others.is_empty() {
            problem.reason += &format!(" {} failed as well.", known::names(&others));
        }
        clues.waiting = match self.waiting() {
            0 => String::new(),
            1 => " Another package waits for it.".into(),
            count => format!(" {count} other packages wait for it."),
        };
        problem.reason += &clues.waiting;
        Some((problem, clues))
    }

    /// How many packages could not be built because of others. The system itself always is one of them.
    fn waiting(&self) -> usize {
        let is_package = |text: &&String| {
            FOLLOWERS[..3].iter().any(|pattern| fits(pattern, text)) && !text.contains("-nixos-system-")
        };
        self.messages.iter().filter(is_package).count()
    }

    fn finish(
        &self,
        rule: &Rule,
        mut problem: Problem,
        message: &str,
        package: Option<&str>,
    ) -> (Problem, Clues) {
        if problem.source.is_none() {
            let is_new = |input: &&Input| self.updated.contains(&input.name);
            let updated: Vec<Input> = self.inputs.iter().filter(is_new).cloned().collect();
            problem.source = blame::source(&updated, message, package, rule.is_nixpkgs).map(Into::into);
        }
        (problem, if rule.is_outside { Clues::default() } else { self.clues() })
    }

    /// The best line that there is, for everything that nobody has thought of.
    fn in_words_of_nix(&self) -> Problem {
        let help = "If this does not help you, copy the report and show it to somebody who knows Nix.";
        let last = || self.others.iter().rev().find(|line| !line.trim().is_empty());
        let Some(message) = self.causes().next().or_else(|| self.messages.last()).or_else(last) else {
            let how = self.code.map_or(String::new(), |code| format!(" It ended with code {code}."));
            return Problem::new("Nix stopped without a reason", ASK_FOR_HELP)
                .because(format!("It did not say what is wrong.{how}"));
        };
        let (_, cause) = cause(message);
        let mut lines = cause.lines().map(str::trim).filter(|line| !line.is_empty());
        let first = lines.next().unwrap_or(message.trim());
        let excerpt = self.known.text(&rules::rest(cause));
        let reason = "These are the words of Nix. This program knows no better ones.";
        if first.chars().count() <= TITLE {
            return Problem::new(known::capital(&self.known.text(first)), help)
                .because(reason)
                .showing(excerpt);
        }
        Problem::new("Nix found a problem", help)
            .because(reason)
            .showing(format!("{}\n{excerpt}", self.known.text(first)).trim_end())
    }
}

fn keep(list: &mut Vec<String>, text: String) {
    if list.len() < MESSAGES {
        list.push(text);
    }
}

/// The last "error:" is the cause. Everything before it only says how Nix got there. "curl error:" is only a note.
pub(super) fn cause(message: &str) -> (&str, &str) {
    let is_start = |at: &usize| {
        let before = message[..*at].trim_end_matches(' ');
        before.is_empty() || before.ends_with(['\n', ':'])
    };
    let last = message.rmatch_indices("error:").map(|(at, _)| at).find(is_start);
    last.map_or(("", message), |at| (&message[..at], message[at + "error:".len()..].trim_start_matches(' ')))
}

/// What a signal means, in the words of the system.
pub fn signal_name(signal: i32) -> String {
    // SAFETY: The text is there for as long as the program runs, or until the next call on this thread.
    unsafe {
        let text = libc::strsignal(signal);
        if text.is_null() {
            return "unknown".into();
        }
        std::ffi::CStr::from_ptr(text).to_string_lossy().to_lowercase()
    }
}

/// Text without the colors that are meant for terminals.
pub fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '\u{1b}' => {
                match letters.next() {
                    Some('[') => {
                        for letter in letters.by_ref() {
                            if ('@'..='~').contains(&letter) {
                                break;
                            }
                        }
                    }
                    // Links and titles go until a bell or another escape.
                    Some(']') => {
                        while letters.next().is_some_and(|letter| letter != '\u{7}' && letter != '\\') {}
                    }
                    _ => {}
                }
            }
            // A line that was written over: only what is left at the end was visible.
            '\r' => {
                if letters.peek().is_some_and(|next| *next != '\n') {
                    plain.truncate(plain.rfind('\n').map_or(0, |at| at + 1));
                }
            }
            '\n' | '\t' => plain.push(letter),
            _ if letter.is_control() => {}
            _ => plain.push(letter),
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use std::{env, fs, path::Path};

    use super::*;
    use crate::{
        engine::{live::Live, lock::Origin, nixlog::Reader},
        util::Scratch,
    };

    const FAILURES: &str = include_str!("failures.txt");

    fn explain(name: &str, lines: &[&str]) -> Problem {
        let mut reader = Reader::new(&Live::default());
        lines.iter().for_each(|line| reader.line(line));
        let folder = match name.split_once('-') {
            Some(("nixos", _)) => "/home/demo/n",
            Some(("eval", _)) => "/home/demo/e",
            _ => "/home/demo/f2",
        };
        reader.failure.known.folder = folder.into();
        reader.failure.explain()
    }

    /// How a problem is written down in `failures.txt`.
    fn text(problem: &Problem) -> String {
        let mut text =
            format!("title: {}\nreason: {}\nadvice: {}\n", problem.title, problem.reason, problem.advice);
        text += &format!("again: {:?}\n", problem.again);
        if let Some(source) = &problem.source {
            text += &format!("source: {source}\n");
        }
        problem.excerpt.lines().for_each(|line| text += &(format!("| {line}").trim_end().to_string() + "\n"));
        text
    }

    /// Every example, with what is said about it. After a change to the rules, `NIX_MANAGER_BLESS=1 cargo test` writes
    /// the new texts into the file. Read them before you keep them.
    #[test]
    fn everything_that_went_wrong_once() {
        let mut result = String::new();
        for part in FAILURES.split("== ").filter(|part| !part.is_empty()) {
            let (name, rest) = part.split_once('\n').unwrap();
            let is_said = |line: &&str| {
                ["title: ", "reason: ", "advice: ", "again: ", "source: ", "|"]
                    .iter()
                    .all(|start| !line.starts_with(start))
            };
            let lines: Vec<&str> = rest.lines().filter(is_said).filter(|line| !line.is_empty()).collect();
            let problem = explain(name, &lines);
            assert!(!problem.reason.is_empty() && !problem.advice.is_empty(), "{name}: {problem:?}");
            result += &format!("== {name}\n{}{}\n\n", text(&problem), lines.join("\n"));
        }
        if env::var_os("NIX_MANAGER_BLESS").is_some() {
            fs::write(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/engine/failures.txt"), &result)
                .unwrap();
            return;
        }
        let pairs = result.lines().zip(FAILURES.lines()).filter(|(new, old)| new != old);
        let different: Vec<String> = pairs.map(|(new, old)| format!("- {old}\n+ {new}")).collect();
        assert!(
            different.is_empty() && result.lines().count() == FAILURES.lines().count(),
            "{}",
            different.join("\n")
        );
    }

    /// Set `NIX_MANAGER_LOGS` to a folder with logs of Nix to see what is said about each.
    #[test]
    #[ignore = "needs logs"]
    fn logs() {
        let folder = env::var("NIX_MANAGER_LOGS").unwrap();
        let mut paths: Vec<_> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()).collect();
        paths.sort();
        for path in paths.iter().filter(|path| path.extension().is_some_and(|end| end == "log")) {
            let said = String::from_utf8_lossy(&fs::read(path).unwrap()).into_owned();
            let name = path.file_stem().unwrap().to_string_lossy();
            println!("== {name}\n{}", text(&explain(&name, &said.lines().collect::<Vec<_>>())));
        }
    }

    #[test]
    fn what_ends_nix_has_a_name() {
        let end = |signal, code| Failure { signal, code, ..Failure::default() }.explain();
        let killed = end(Some(libc::SIGKILL), None);
        assert_eq!(killed.title, "Nix was stopped by the system");
        assert!(killed.reason.contains("signal 9 (killed)") && killed.reason.contains("memory"));
        assert!(end(Some(libc::SIGSEGV), None).reason.contains("segmentation fault"));
        assert!(end(None, Some(3)).reason.contains("code 3"));
    }

    #[test]
    fn the_source_that_brought_it() {
        let input = |name: &str, url: &str| Input {
            name: name.into(),
            origin: Origin::from_url(url),
            ..Input::default()
        };
        let mut failure = Failure {
            inputs: vec![
                input("nixpkgs", "github:NixOS/nixpkgs/nixos-unstable"),
                input("bar", "github:a/bar"),
            ],
            updated: vec!["nixpkgs".into()],
            ..Failure::default()
        };
        failure.say("error: 'neofetch' has been removed because nobody looks after it.");
        assert_eq!(failure.explain().source.as_deref(), Some("nixpkgs"));

        // Nix does not name it when it only loads what the lock file says.
        let mut failure = Failure { inputs: vec![input("bar", "github:a/bar")], ..Failure::default() };
        failure.say(
            "error:\n… while fetching the input 'github:a/bar/23bf'\n\nerror: Failed to open archive (Source threw \
             exception: error: unable to download 'https://github.com/a/bar/x.tar.gz': HTTP error 404\n\nresponse body:",
        );
        let problem = failure.explain();
        assert_eq!(
            (&*problem.title, problem.source.as_deref()),
            ("The source bar cannot be read", Some("bar"))
        );
    }

    #[test]
    fn a_missing_file_can_be_there() {
        let scratch = Scratch::new("missing");
        fs::write(scratch.0.join("new.nix"), "{ }").unwrap();
        fs::write(scratch.0.join(".gitmodules"), "[submodule \"x\"]\n\tpath = secrets\n").unwrap();
        let title = |file: &str| {
            let known = Known { folder: scratch.0.clone(), ..Known::default() };
            let mut failure = Failure { known, ..Failure::default() };
            // The configuration was copied into the store before it was read.
            let path = "/nix/store/2a9ndycl5khjjxsbb9dyflq4q9382rsi-source";
            failure.say(&format!("error: path '{path}/{file}' does not exist"));
            failure.explain().title
        };
        assert_eq!(title("new.nix"), "Git does not know new.nix yet");
        assert_eq!(title("gone.nix"), "gone.nix is missing");
        assert_eq!(title("secrets/key.nix"), "secrets/key.nix is left out");
    }

    #[test]
    fn without_a_way_out_no_server_is_to_blame() {
        let known = Known { is_offline: true, ..Known::default() };
        let mut failure = Failure { known, ..Failure::default() };
        failure.say(
            "error: unable to download 'https://cache.nixos.org/x': Could not resolve host: cache.nixos.org",
        );
        assert_eq!(failure.explain().title, "There is no connection to the internet");
    }

    #[test]
    fn short_messages_of_git() {
        let title = |said: &str| Problem::of(&anyhow::anyhow!("{said}")).title;
        assert_eq!(title("no such thing"), "No such thing");
        assert_eq!(
            title("repository path '/x' is not owned by current user"),
            "The configuration belongs to somebody else"
        );
        let said = "could not read Username for 'https://github.com': terminal prompts disabled";
        assert_eq!(Problem::known(said, Some("bar")).unwrap().title, "The source bar cannot be read");
    }

    #[test]
    fn warnings_of_a_configuration_that_works() {
        let mut failure = Failure::default();
        failure.warn("evaluation warning: The option `a.b' defined in `/nix/store/x-source/host.nix' has been renamed to `a.c'.");
        failure.warn("evaluation warning: Something\nis old.");
        failure.warn("warning: Git tree '/home/demo/n' is dirty");
        failure.warn("warning: unable to download 'https://cache.example.org/nix-cache-info': HTTP error 500; retrying in 300 ms");
        assert_eq!(failure.silent_servers().into_iter().collect::<Vec<_>>(), ["cache.example.org"]);
        assert_eq!(failure.notes(), ["a.b is called a.c now. It is in host.nix", "Something is old."]);
    }

    #[test]
    fn a_bug_is_an_error_like_any_other() {
        assert_eq!(guarded(|| Ok(5)).unwrap(), 5);
        assert_eq!(guarded::<()>(|| anyhow::bail!("no")).unwrap_err().to_string(), "no");
        let problem = Problem::of(&guarded::<()>(|| panic!("index {}", 7)).unwrap_err());
        assert_eq!((&problem.title[..], &problem.excerpt[..]), ("This should not have happened", "index 7"));
    }

    #[test]
    fn text_without_colors() {
        assert_eq!(plain("\u{1b}[31;1merror:\u{1b}[0m a\r\nold\rnew\u{1b}]8;;x\u{7}!"), "error: a\nnew!");
    }
}
