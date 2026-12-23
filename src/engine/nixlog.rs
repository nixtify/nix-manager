//! Understands what Nix says about its work (`--log-format internal-json`) and turns it into tiles, bytes and phases.

use std::{
    borrow::Cow,
    collections::{HashMap, VecDeque},
    process::Command,
    time::{Duration, Instant},
};

use anyhow::Result;
use serde::Deserialize;

use super::{
    explain::{self, Failure},
    live::{ItemKind, ItemState, Live},
    run, store,
};
use crate::util::Cancel;

/// Numbers that Nix gives to kinds of work and to news about them.
mod number {
    pub const COPY_PATH: u32 = 100;
    pub const FILE_TRANSFER: u32 = 101;
    pub const BUILD: u32 = 105;
    pub const OPTIMISE: u32 = 106;
    pub const SUBSTITUTE: u32 = 108;
    pub const FETCH_TREE: u32 = 112;
    pub const LOG_LINE: u32 = 101;
    pub const PHASE: u32 = 104;
    pub const PROGRESS: u32 = 105;
}

/// How many of the last lines of a build are kept, in case it fails.
const TAIL: usize = 40;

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
    Build(String, VecDeque<String>),
    Transfer(u64),
    Source,
    Other,
}

/// What Nix said it is going to do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub builds: Vec<String>,
    pub fetches: Vec<String>,
    pub download: u64,
    pub unpacked: u64,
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
    /// Bytes of downloads that have ended.
    received: u64,
    /// Files that were read while working out a system, and how many there were last time.
    pub files: usize,
    pub files_expected: usize,
    pub failure: Failure,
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
            files: 0,
            files_expected: 0,
            failure: Failure::default(),
            shows_plan: true,
        }
    }

    pub fn without_tiles(mut self) -> Self {
        self.shows_plan = false;
        self
    }

    pub fn line(&mut self, line: &str) {
        let Some(json) = line.strip_prefix("@nix ") else {
            if !line.trim().is_empty() {
                self.failure.say(line);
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
                        (item.state, item.since) = (ItemState::Active, Some(Instant::now()));
                    }
                }
                Work::Path(first.to_string())
            }
            number::BUILD => {
                if self.shows_plan {
                    let mut live = self.live.lock();
                    let item = live.item(first, ItemKind::Build);
                    (item.state, item.since) = (ItemState::Active, Some(Instant::now()));
                }
                Work::Build(first.to_string(), VecDeque::new())
            }
            number::FILE_TRANSFER => Work::Transfer(0),
            number::FETCH_TREE => {
                let text = source(&line.text);
                self.live.line(text.clone(), "");
                self.live.now(format!("Getting {text}"));
                Work::Source
            }
            number::OPTIMISE => Work::Other,
            _ => return,
        };
        self.works.insert(line.id, work);
        let _ = line.parent;
    }

    fn news(&mut self, line: &Line) {
        let Some(work) = self.works.get_mut(&line.id) else { return };
        match (line.kind, work) {
            (number::PROGRESS, Work::Transfer(bytes)) => {
                let now = line.fields.first().map_or(0, Field::number);
                // A download that starts again counts from zero.
                self.received = self.received.saturating_sub(*bytes) + now;
                *bytes = now;
                self.live.lock().receive(self.received);
            }
            (number::PROGRESS, Work::Path(path)) if self.shows_plan => {
                let mut live = self.live.lock();
                let item = live.item(path, ItemKind::Download);
                item.done = line.fields.first().map_or(0, Field::number);
                item.size = line.fields.get(1).map_or(0, Field::number);
            }
            (number::PHASE, Work::Build(path, _)) if self.shows_plan => {
                let phase = phase(line.fields.first().map(Field::text).unwrap_or_default());
                self.live.lock().item(path, ItemKind::Build).phase = phase;
            }
            (number::LOG_LINE, Work::Build(path, tail)) => {
                if tail.len() == TAIL {
                    tail.pop_front();
                }
                let text = explain::plain(line.fields.first().map(Field::text).unwrap_or_default());
                if self.shows_plan && !text.trim().is_empty() {
                    self.live.lock().item(path, ItemKind::Build).said = text.trim().to_string();
                }
                tail.push_back(text);
            }
            _ => {}
        }
    }

    fn stop(&mut self, id: u64) {
        match self.works.remove(&id) {
            Some(Work::Path(path)) => self.end(&path, ItemKind::Download),
            Some(Work::Build(path, tail)) => {
                self.failure.remember_build(&path, tail.into());
                self.end(&path, ItemKind::Build);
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
            (item.state, item.ended) = (ItemState::Done, Some(Instant::now()));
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
        if text.starts_with("evaluating file") {
            self.files += 1;
            self.live.lock().counted = (self.files, self.files_expected);
            if let Some(path) = text.split('\'').nth(1) {
                self.live.line(short_path(path), "");
            }
            if self.files_expected > 0 {
                // The number only fits roughly, so the last bit is left open.
                let share = self.files as f64 / self.files_expected as f64;
                self.live.lock().fraction = Some(share.min(0.97));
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
                && text.contains("builder failed")
                && let Some(path) = text.split('\'').find(|part| part.ends_with(".drv"))
            {
                self.live.lock().item(path, ItemKind::Build).state = ItemState::Failed;
            }
            self.failure.say(&text);
        }
    }
}

/// Runs a Nix command and shows its work. The result is what it printed.
pub fn follow(command: Command, cancel: &Cancel, reader: &mut Reader) -> Result<String> {
    let mut command = command;
    command.args(["--log-format", "internal-json"]);
    let outcome = run::follow(command, cancel, |line| reader.line(line))?;
    if !outcome.is_ok() {
        return Err(std::mem::take(&mut reader.failure).explain().into());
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

/// "fetching github input 'github:NixOS/nixpkgs/…'"
fn source(text: &str) -> String {
    let name = text.split('\'').nth(1).unwrap_or_default();
    let name = name.split_once(':').map_or(name, |(_, rest)| rest).trim_start_matches("https://");
    let short: Vec<&str> = name.split(['/', '?']).take(2).collect();
    if short.concat().is_empty() { "a source".into() } else { short.join("/") }
}

/// The part of a path that people know: without the store, or without the folder of the configuration.
fn short_path(path: &str) -> String {
    let inside = path.strip_prefix(store::STORE).and_then(|rest| rest.split_once('/'));
    let path = inside.map_or(path, |(_, rest)| rest);
    path.trim_end_matches("/default.nix").to_string()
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
            assert_eq!(fractions, [0.0, 0.0, 0.25]);
            assert_eq!((state.items[0].name.as_str(), state.items[0].phase), ("bad", "Compiling"));
        }
        reader.line(r#"@nix {"action":"stop","id":3}"#);
        reader.line(r#"@nix {"action":"stop","id":1}"#);
        reader.line(r#"@nix {"action":"msg","level":0,"msg":"\u001b[31;1merror:\u001b[0m Cannot build '\u001b[35;1m/nix/store/wnkxxsbp8nimzhfvbrdswcvd1jnllnpw-bad-1.0.drv\u001b[0m'.\n       Reason: \u001b[31;1mbuilder failed with exit code 3\u001b[0m."}"#);
        assert_eq!(live.lock().items[0].state, ItemState::Failed);
        assert_eq!(live.lock().items[2].state, ItemState::Done);
        let problem = reader.failure.explain();
        assert_eq!(problem.title, "bad 1.0 could not be built");
        assert_eq!(problem.excerpt, "it broke");
    }

    #[test]
    fn words_for_people() {
        assert_eq!(source("fetching github input 'github:NixOS/nixpkgs/23bf'"), "NixOS/nixpkgs");
        assert_eq!(source("fetching"), "a source");
        assert_eq!(short_path("/nix/store/6wh9f09qafcnym5jy5r2jj7a2qp6yg1h-source/lib/default.nix"), "lib");
        assert_eq!(duration(Duration::from_secs(200)), "3 min 20 s");
        assert_eq!(phase("strangePhase"), "Finishing");
    }
}
