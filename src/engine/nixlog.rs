//! Understands what Nix says about its work (`--log-format internal-json`) and turns it into tiles, bytes and phases.

use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use anyhow::Result;
use serde::Deserialize;

use super::{
    explain::{self, Build, Clues, Failure, Problem},
    known::Known,
    live::{Doing, ItemKind, ItemState, Live},
    run::{self, Outcome},
    store,
};
use crate::util::Cancel;

/// Numbers that Nix gives to kinds of work and to news about them.
mod number {
    /// Only has a text that says what it is.
    pub const UNKNOWN: u32 = 0;
    pub const COPY_PATH: u32 = 100;
    pub const FILE_TRANSFER: u32 = 101;
    pub const BUILD: u32 = 105;
    pub const OPTIMISE: u32 = 106;
    pub const SUBSTITUTE: u32 = 108;
    pub const WAITING: u32 = 111;
    pub const FETCH_TREE: u32 = 112;
    pub const FILE_LINKED: u32 = 100;
    pub const LOG_LINE: u32 = 101;
    pub const PHASE: u32 = 104;
    pub const PROGRESS: u32 = 105;
    pub const POST_BUILD_LOG_LINE: u32 = 107;
}

/// How many of the last lines of a build are kept, in case it fails.
const TAIL: usize = 40;
/// The level of what is not good, but does not stop the work.
const WARNING: u32 = 1;
/// What Nix says beyond this level is only about itself.
const TALKATIVE: u32 = 4;

#[derive(Deserialize)]
struct Line<'a> {
    action: &'a str,
    #[serde(default)]
    id: u64,
    #[serde(default)]
    parent: u64,
    #[serde(default, rename = "type")]
    kind: u32,
    #[serde(default)]
    level: u32,
    #[serde(default, borrow)]
    fields: Vec<Field<'a>>,
    #[serde(default, borrow)]
    msg: Cow<'a, str>,
    #[serde(default, borrow)]
    text: Cow<'a, str>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Field<'a> {
    Number(u64),
    #[serde(borrow)]
    Text(Cow<'a, str>),
    Other(serde::de::IgnoredAny),
}

impl Field<'_> {
    fn number(&self) -> u64 {
        if let Self::Number(number) = self { *number } else { 0 }
    }

    fn text(&self) -> &str {
        if let Self::Text(text) = self { text } else { "" }
    }
}

enum Work {
    /// Downloading or copying a path of the store.
    Path(String),
    Build(Build),
    Transfer(Transfer),
    /// A source with its revision, and what comes after this.
    Source(String, String, Doing),
    /// Waiting for something, for example until another program is done.
    Waiting,
    Other,
}

/// Something that comes through the network.
#[derive(Default)]
struct Transfer {
    /// What it is for, if that is one path of the store.
    path: Option<String>,
    arrived: u64,
    all: u64,
}

/// What Nix said it is going to do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub builds: Vec<String>,
    pub fetches: Vec<String>,
    pub download: u64,
    pub unpacked: u64,
    /// Servers with packages that did not answer, so what they have is among the builds.
    pub silent: BTreeSet<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Listing {
    Nothing,
    Builds,
    Fetches,
}

pub struct Reader {
    live: Live,
    works: HashMap<u64, Work>,
    listing: Listing,
    pub plan: Plan,
    /// Bytes of all downloads so far, and how many they have together.
    received: u64,
    expected: u64,
    pub failure: Failure,
    /// What is left of it once it is explained.
    pub clues: Clues,
    /// Whether the plan becomes tiles.
    shows_plan: bool,
}

impl Reader {
    pub fn new(live: &Live) -> Self {
        Self {
            live: live.clone(),
            works: HashMap::new(),
            listing: Listing::Nothing,
            plan: Plan::default(),
            received: 0,
            expected: 0,
            failure: Failure::default(),
            clues: Clues::default(),
            shows_plan: true,
        }
    }

    pub fn without_tiles(mut self) -> Self {
        self.shows_plan = false;
        self
    }

    /// What went wrong, once the command has ended. `folder` is where the configuration is.
    pub fn explain(&mut self, outcome: &Outcome, folder: PathBuf) -> Problem {
        let mut failure = std::mem::take(&mut self.failure);
        failure.known = Known { folder, ..Known::here() };
        (failure.code, failure.signal) = (outcome.code, outcome.signal);
        let (problem, clues) = failure.explain_with_clues();
        self.clues = clues;
        problem
    }

    pub fn line(&mut self, line: &str) {
        self.live.lock().silence.end();
        let Some(json) = line.strip_prefix("@nix ") else {
            if !line.trim().is_empty() {
                self.failure.hear(line);
            }
            return;
        };
        let Ok(line) = serde_json::from_str::<Line>(json) else { return };
        match line.action {
            "result" => self.news(&line),
            "start" => self.start(&line),
            "stop" => self.stop(line.id),
            "msg" => self.message(&line),
            _ => {}
        }
    }

    fn start(&mut self, line: &Line) {
        let first = line.fields.first().map(Field::text).unwrap_or_default();
        let work = match line.kind {
            number::SUBSTITUTE | number::COPY_PATH if first.starts_with(store::STORE) => {
                if self.shows_plan {
                    let mut live = self.live.lock();
                    let item = live.item(first, ItemKind::Download);
                    if item.state == ItemState::Waiting && line.kind == number::COPY_PATH {
                        item.begin();
                    }
                }
                Work::Path(first.to_string())
            }
            number::BUILD => {
                if self.shows_plan {
                    self.live.lock().item(first, ItemKind::Build).begin();
                }
                Work::Build(Build { path: first.to_string(), ..Build::default() })
            }
            number::FILE_TRANSFER => {
                let path = match self.works.get(&line.parent) {
                    Some(Work::Path(path)) if self.shows_plan => Some(path.clone()),
                    _ => None,
                };
                Work::Transfer(Transfer { path, ..Transfer::default() })
            }
            number::FETCH_TREE | number::UNKNOWN => {
                let Some((doing, next)) = doing(&line.text) else { return };
                let (name, revision) = source(&line.text);
                self.live.source(&name, &revision, doing);
                self.live.now(match doing {
                    Doing::Copying => format!("Copying {name} into the store"),
                    _ => format!("Getting {name}"),
                });
                Work::Source(name, revision, next)
            }
            number::OPTIMISE => Work::Other,
            number::WAITING => {
                self.live.lock().silence.read(line.id, &explain::plain(&line.text));
                Work::Waiting
            }
            _ => return,
        };
        self.works.insert(line.id, work);
    }

    fn news(&mut self, line: &Line) {
        let Some(work) = self.works.get_mut(&line.id) else { return };
        match (line.kind, work) {
            (number::PROGRESS, Work::Transfer(transfer)) => {
                let now = line.fields.first().map_or(0, Field::number);
                let all = line.fields.get(1).map_or(0, Field::number);
                // A download that starts again counts from zero.
                self.received = self.received.saturating_sub(transfer.arrived) + now;
                self.expected = self.expected.saturating_sub(transfer.all) + all;
                (transfer.arrived, transfer.all) = (now, all);
                let mut live = self.live.lock();
                live.receive(self.received);
                live.silence.arrive();
                if let Some(path) = &transfer.path {
                    let item = live.item(path, ItemKind::Download);
                    (item.arrived, item.to_arrive) = (now, all);
                } else if self.plan.download == 0 {
                    // Nobody says in advance how large the sources are.
                    live.to_receive = self.expected;
                }
            }
            (number::PROGRESS, Work::Path(path)) if self.shows_plan => {
                let mut live = self.live.lock();
                let item = live.item(path, ItemKind::Download);
                item.done = line.fields.first().map_or(0, Field::number);
                item.size = line.fields.get(1).map_or(0, Field::number);
                live.silence.arrive();
            }
            (number::PHASE, Work::Build(build)) => {
                build.phase = line.fields.first().map(Field::text).unwrap_or_default().to_string();
                if self.shows_plan {
                    self.live.lock().item(&build.path, ItemKind::Build).phase = phase(&build.phase);
                }
            }
            (number::LOG_LINE, Work::Build(build)) => {
                let text = explain::plain(line.fields.first().map(Field::text).unwrap_or_default());
                // Not every builder tells Nix itself what it does.
                if let Some(phase) = text.strip_prefix("Running phase: ") {
                    build.phase = phase.trim().to_string();
                }
                if !text.trim().is_empty() {
                    let mut live = self.live.lock();
                    live.silence.words(builder(&build.path), text.trim());
                    if self.shows_plan {
                        live.item(&build.path, ItemKind::Build).said = text.trim().to_string();
                    }
                }
                if build.lines.len() == TAIL {
                    build.lines.pop_front();
                }
                build.lines.push_back(text);
            }
            _ => {}
        }
    }

    fn stop(&mut self, id: u64) {
        match self.works.remove(&id) {
            Some(Work::Path(path)) => self.end(&path, ItemKind::Download),
            Some(Work::Waiting) => self.live.lock().silence.is_over(id),
            Some(Work::Source(name, revision, next)) => self.live.source(&name, &revision, next),
            // The archive of a source is here. What takes long comes now.
            Some(Work::Transfer(_)) => {
                for work in self.works.values() {
                    if let Work::Source(name, revision, Doing::Unpacking) = work {
                        self.live.source(name, revision, Doing::Unpacking);
                        self.live.now(format!("Unpacking {name}"));
                    }
                }
            }
            Some(Work::Build(build)) => {
                self.end(&build.path, ItemKind::Build);
                self.failure.remember_build(build);
            }
            _ => {}
        }
    }

    fn end(&self, path: &str, kind: ItemKind) {
        if !self.shows_plan {
            return;
        }
        let mut live = self.live.lock();
        let item = live.item(path, kind);
        if item.state != ItemState::Failed {
            item.end(ItemState::Done);
        }
    }

    fn message(&mut self, line: &Line) {
        let text = line.msg.as_ref();
        if let Some(path) = text.strip_prefix("  /nix/store/") {
            let path = format!("{}{}", store::STORE, path.trim());
            let kind = match self.listing {
                Listing::Nothing => return,
                Listing::Builds => {
                    self.plan.builds.push(path.clone());
                    ItemKind::Build
                }
                Listing::Fetches => {
                    self.plan.fetches.push(path.clone());
                    ItemKind::Download
                }
            };
            if self.shows_plan {
                self.live.lock().item(&path, kind);
            }
            return;
        }
        self.listing = Listing::Nothing;
        // Nix also says that on the level of errors, but only what begins with that word is one.
        let waits = self.live.lock().silence.read(0, &explain::plain(text));
        if waits && !text.contains("error:") {
            return;
        }
        if text.starts_with("evaluating file") {
            if let Some(path) = text.split('\'').nth(1) {
                let mut live = self.live.lock();
                live.reading.note(path);
                live.fraction = live.reading.share();
            }
        } else if text.ends_with("will be built:") {
            self.listing = Listing::Builds;
        } else if text.contains("will be fetched") {
            self.listing = Listing::Fetches;
            (self.plan.download, self.plan.unpacked) = sizes(text);
            let mut live = self.live.lock();
            (live.to_receive, live.to_unpack) = (self.plan.download, self.plan.unpacked);
        } else if line.level == 0 {
            let text = explain::plain(text);
            if self.shows_plan
                && let Some((path, _)) = explain::broken(&text)
            {
                self.live.lock().item(&path, ItemKind::Build).end(ItemState::Failed);
            }
            self.failure.say(&text);
        } else if line.level == WARNING {
            self.failure.warn(text);
        }
    }
}

/// Writes out what Nix says as lines that people can read. Only the numbers of its progress are left out.
#[derive(Default)]
pub struct Transcript {
    builds: HashMap<u64, String>,
}

impl Transcript {
    pub fn read(&mut self, line: &str) -> Option<String> {
        let Some(json) = line.strip_prefix("@nix ") else { return Some(explain::plain(line)) };
        let Ok(line) = serde_json::from_str::<Line>(json) else { return Some(explain::plain(line)) };
        let first = line.fields.first().map(Field::text).unwrap_or_default();
        let text = match (line.action, line.kind) {
            ("msg", _) => line.msg.into_owned(),
            ("start", number::BUILD) => {
                self.builds.insert(line.id, builder(first).into());
                format!("building '{first}'")
            }
            ("start", _) if line.level <= TALKATIVE && !line.text.is_empty() => line.text.into_owned(),
            ("result", number::LOG_LINE | number::POST_BUILD_LOG_LINE) => self.said(line.id, first),
            ("result", number::PHASE) => self.said(line.id, &format!("Running phase: {first}")),
            ("stop", _) => {
                self.builds.remove(&line.id);
                return None;
            }
            _ => return None,
        };
        Some(explain::plain(&text))
    }

    /// Several builds talk at the same time, so each line says whose it is.
    fn said(&self, id: u64, text: &str) -> String {
        self.builds.get(&id).map_or_else(|| text.into(), |name| format!("{name}> {text}"))
    }
}

/// What stands before every line of a build in a transcript: "/nix/store/4q77…-mpv-0.42.0.drv" → "mpv-0.42.0"
pub fn builder(path: &str) -> &str {
    let name =
        path.strip_prefix(store::STORE).and_then(|name| name.split_once('-')).map_or(path, |(_, name)| name);
    name.trim_end_matches(".drv")
}

/// Runs a Nix command and shows its work. The result is what it printed.
pub fn follow(command: Command, cancel: &Cancel, reader: &mut Reader) -> Result<String> {
    let mut command = command;
    command.args(["--log-format", "internal-json"]);
    let log = reader.live.log.clone();
    let folder = command.get_current_dir().map(Path::to_path_buf).unwrap_or_default();
    let outcome = run::follow(command, &log, cancel, |line| reader.line(line))?;
    if !outcome.is_ok() {
        return Err(reader.explain(&outcome, folder).into());
    }
    Ok(outcome.stdout)
}

/// "(678.7 MiB download, 2.5 GiB unpacked)"
fn sizes(text: &str) -> (u64, u64) {
    let Some((_, inner)) = text.split_once("fetched (") else { return (0, 0) };
    let mut parts = inner.split(", ").map(|part| {
        let mut words = part.split_whitespace();
        let number: f64 = words.next().and_then(|word| word.parse().ok()).unwrap_or_default();
        let unit = match words.next() {
            Some("KiB") => 10,
            Some("MiB") => 20,
            Some("GiB") => 30,
            Some("TiB") => 40,
            _ => 0,
        };
        (number * f64::from(unit).exp2()) as u64
    });
    (parts.next().unwrap_or_default(), parts.next().unwrap_or_default())
}

/// The steps of a build in words for people.
fn phase(name: &str) -> &'static str {
    match name {
        "unpackPhase" => "Unpacking",
        "patchPhase" | "autoreconfPhase" | "updateAutotoolsGnuConfigScriptsPhase" => "Preparing",
        "configurePhase" => "Configuring",
        "buildPhase" => "Compiling",
        "checkPhase" | "installCheckPhase" => "Testing",
        "installPhase" => "Installing",
        _ => "Finishing",
    }
}

/// What Nix does with a source, and what comes after that. Copies of single files are not worth a word.
fn doing(text: &str) -> Option<(Doing, Doing)> {
    if text.starts_with("fetching") || (text.starts_with("unpacking") && text.ends_with("Git cache")) {
        Some((Doing::Downloading, Doing::Unpacking))
    } else if text.starts_with("copying '«") && text.ends_with("»/' to the store") {
        Some((Doing::Copying, Doing::Done))
    } else {
        None
    }
}

/// "unpacking 'github:NixOS/nixpkgs/23bf…' into the Git cache", as a name and a revision.
fn source(text: &str) -> (String, String) {
    let name = text.split('\'').nth(1).unwrap_or_default();
    let name = name.trim_start_matches('«').split(['»', '?']).next().unwrap_or_default();
    let name = name.split_once(':').map_or(name, |(_, rest)| rest).trim_start_matches("https://");
    let is_revision = |part: &&str| part.len() == 40 && part.bytes().all(|byte| byte.is_ascii_hexdigit());
    let revision = name.split('/').find(is_revision).map(|part| part[..7].to_string()).unwrap_or_default();
    let short: Vec<&str> = name.split('/').take(2).collect();
    (if short.concat().is_empty() { "a source".into() } else { short.join("/") }, revision)
}

/// "3 min 20 s", for times that people wait for.
pub fn duration(time: Duration) -> String {
    let seconds = time.as_secs();
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => format!("{} min {:02} s", seconds / 60, seconds % 60),
        _ => format!("{} h {:02} min", seconds / 3600, seconds % 3600 / 60),
    }
}

/// "12,040", because long numbers are hard to read.
pub fn figure(value: usize) -> String {
    let digits = value.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// Size of a file that Nix has just replaced by a link.
pub fn linked(line: &str) -> Option<u64> {
    let line: Line = serde_json::from_str(line.strip_prefix("@nix ")?).ok()?;
    (line.action == "result" && line.kind == number::FILE_LINKED)
        .then(|| line.fields.first())?
        .map(Field::number)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = r#"
@nix {"action":"msg","level":3,"msg":"these 2 derivations will be built:"}
@nix {"action":"msg","level":3,"msg":"  /nix/store/wnkxxsbp8nimzhfvbrdswcvd1jnllnpw-bad-1.0.drv"}
@nix {"action":"msg","level":3,"msg":"  /nix/store/ankxxsbp8nimzhfvbrdswcvd1jnllnpw-good-2.0.drv"}
@nix {"action":"msg","level":3,"msg":"these 1 paths will be fetched (1.5 MiB download, 2.0 GiB unpacked):"}
@nix {"action":"msg","level":3,"msg":"  /nix/store/6wh9f09qafcnym5jy5r2jj7a2qp6yg1h-mpv-0.42.0"}
@nix {"action":"start","fields":["/nix/store/6wh9f09qafcnym5jy5r2jj7a2qp6yg1h-mpv-0.42.0","https://cache.nixos.org","local"],"id":1,"level":3,"parent":0,"text":"copying","type":100}
@nix {"action":"start","fields":["https://cache.nixos.org/nar/x"],"id":2,"level":4,"parent":1,"text":"","type":101}
@nix {"action":"result","fields":[700,1000,0,0],"id":2,"type":105}
@nix {"action":"result","fields":[50,200,0,0],"id":1,"type":105}
@nix {"action":"start","fields":["/nix/store/wnkxxsbp8nimzhfvbrdswcvd1jnllnpw-bad-1.0.drv","",1,1],"id":3,"level":3,"parent":0,"text":"","type":105}
@nix {"action":"result","fields":["buildPhase"],"id":3,"type":104}
@nix {"action":"result","fields":["it \u001b[31mbroke"],"id":3,"type":101}
"#;

    #[test]
    fn a_build_that_fails() {
        let live = Live::new(&[]);
        let mut reader = Reader::new(&live);
        LOG.lines().for_each(|line| reader.line(line));
        assert_eq!((reader.plan.builds.len(), reader.plan.fetches.len()), (2, 1));
        assert_eq!((reader.plan.download, reader.plan.unpacked), (1572864, 2 << 30));
        {
            let state = live.lock();
            assert_eq!(state.received, 700);
            let fractions: Vec<f64> = state.items.iter().map(|item| item.fraction()).collect();
            // How much of the archive has come, and not how much of it is unpacked.
            assert_eq!(fractions, [0.0, 0.0, 0.7]);
            assert_eq!((state.items[0].name.as_str(), state.items[0].phase), ("bad", "Compiling"));
        }
        reader.line(r#"@nix {"action":"stop","id":3}"#);
        reader.line(r#"@nix {"action":"stop","id":1}"#);
        reader.line(r#"@nix {"action":"msg","level":0,"msg":"\u001b[31;1merror:\u001b[0m Cannot build '\u001b[35;1m/nix/store/wnkxxsbp8nimzhfvbrdswcvd1jnllnpw-bad-1.0.drv\u001b[0m'.\n       Reason: \u001b[31;1mbuilder failed with exit code 3\u001b[0m."}"#);
        assert_eq!(live.lock().items[0].state, ItemState::Failed);
        assert_eq!(live.lock().items[2].state, ItemState::Done);
        assert!(live.lock().items.iter().all(|item| item.took.is_some() == (item.name != "good")));
        let problem = reader.failure.explain();
        assert_eq!(problem.title, "bad 1.0 could not be built");
        assert_eq!(&*problem.excerpt, "it broke");
    }

    #[test]
    fn a_transcript_leaves_numbers_out() {
        let mut transcript = Transcript::default();
        let lines: Vec<String> = LOG.lines().skip(6).filter_map(|line| transcript.read(line)).collect();
        assert_eq!(
            lines,
            [
                "copying",
                "building '/nix/store/wnkxxsbp8nimzhfvbrdswcvd1jnllnpw-bad-1.0.drv'",
                "bad-1.0> Running phase: buildPhase",
                "bad-1.0> it broke",
            ]
        );
        assert_eq!(transcript.read("\u{1b}[1mplain\u{1b}[0m").as_deref(), Some("plain"));
        assert_eq!(
            transcript.read("@nix {\"action\":\"msg\",").as_deref(),
            Some("@nix {\"action\":\"msg\",")
        );
    }

    #[test]
    fn words_for_people() {
        let revision = "23bf3288d87fd6d46b0f2ef6e7050b770839f5d6";
        let known = ("NixOS/nixpkgs".to_string(), "23bf328".to_string());
        let unpacking = format!("unpacking 'github:NixOS/nixpkgs/{revision}' into the Git cache");
        let copying =
            format!("copying '«github:NixOS/nixpkgs/{revision}?narHash=sha256-Nx%3D»/' to the store");
        assert_eq!((source(&unpacking), source(&copying)), (known.clone(), known));
        assert_eq!(source("fetching"), ("a source".into(), String::new()));
        assert_eq!(doing(&unpacking), Some((Doing::Downloading, Doing::Unpacking)));
        assert_eq!(doing(&copying), Some((Doing::Copying, Doing::Done)));
        assert_eq!(doing("copying '«github:NixOS/nixpkgs»/pkgs/a.sh' to the store"), None);
        assert_eq!([7, 412, 1204, 5_430_000].map(figure), ["7", "412", "1,204", "5,430,000"]);
        assert_eq!(linked(r#"@nix {"action":"result","fields":[4096,8],"id":1,"type":100}"#), Some(4096));
        assert_eq!(linked(r#"@nix {"action":"result","fields":[4096,8],"id":1,"type":105}"#), None);
        assert_eq!(duration(Duration::from_secs(200)), "3 min 20 s");
        assert_eq!(phase("strangePhase"), "Finishing");
    }
}
