//! Builds a new version of the system next to the running one. Nothing changes until it is switched on: the new lock
//! file lies beside the program's own files, and only goes into the configuration together with the switch.

use std::{
    collections::{BTreeMap, hash_map::DefaultHasher},
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::{
    check,
    edit::Edit,
    generations,
    lists::{self, Change},
    live::Live,
    lock,
    nixlog::{self, Plan, Reader},
    place::{self, Place},
    root, run,
    store::{self, Changes},
    switches::{self, Values},
};
use crate::{paths, util, util::Cancel};

pub const LOOK_UP: &str = "Look up";
pub const WORK_OUT: &str = "Work out";
pub const BUILD: &str = "Download and build";
pub const COMPARE: &str = "Compare";
pub const PASSWORD: &str = "Password";
pub const SWITCH: &str = "Switch";

pub const STEPS: [(&str, &str); 4] =
    [(LOOK_UP, "search"), (WORK_OUT, "sparkles"), (BUILD, "download"), (COMPARE, "compare")];
pub const SWITCH_STEPS: [(&str, &str); 2] = [(PASSWORD, "lock"), (SWITCH, "power")];

/// How many old lock files are kept.
const KEPT_LOCKS: usize = 10;

/// How many warnings of the configuration are shown.
const NOTES: usize = 5;

/// What somebody wants to have: newer sources, other switches, or simply what the configuration says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Order {
    pub place: Place,
    /// The sources to update, each with the revision that was shown.
    pub updates: BTreeMap<String, String>,
    pub switches: Values,
    /// Changes to the lists of programs.
    pub programs: Vec<Change>,
}

impl Order {
    /// Adds what a system that still waits has changed, because a new one takes its place. Sources are only taken over if
    /// none were chosen.
    pub fn include(&mut self, waiting: &Prepared) {
        if waiting.place() != self.place {
            return;
        }
        if self.updates.is_empty() {
            self.updates = waiting.sources().into_iter().map(|(name, _, new)| (name, new)).collect();
        }
        let mut switches = waiting.switches.clone();
        switches.append(&mut self.switches);
        self.switches = switches;
        let older = waiting.programs.iter().filter(|change| !self.programs.contains(change)).cloned();
        self.programs = older.chain(self.programs.iter().cloned()).collect();
    }
}

/// A system that is worked out, but not built.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Worked {
    /// Fits to one state of the configuration and one lock file only.
    pub(super) key: String,
    pub(super) recipe: String,
    pub builds: Vec<String>,
    pub fetches: Vec<String>,
    pub download: u64,
    pub unpacked: u64,
    /// What the configuration warns about, although it works.
    pub notes: Vec<String>,
}

/// A system that is built and waits to be switched on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prepared {
    pub system: String,
    pub folder: PathBuf,
    pub host: String,
    pub created: i64,
    pub updated: Vec<String>,
    pub switches: Values,
    pub programs: Vec<Change>,
    pub changes: Changes,
    /// What somebody should know about how it was built.
    pub warnings: Vec<String>,
    /// The kernel or something else that only a restart can replace is new.
    pub needs_restart: bool,
    /// The same system that is running already.
    pub is_same: bool,
    lock_before: String,
    lock_after: String,
    edit: Option<Edit>,
    fingerprint: String,
}

fn worked_file(key: &str) -> PathBuf {
    place::cache(&format!("worked-{key}.json"))
}

fn prepared_file() -> PathBuf {
    paths::state_dir().join("prepared.json")
}

/// Holds the built system, so that a clean-up does not take it away.
fn result_link() -> PathBuf {
    paths::state_dir().join("next")
}

/// Writes the lock file with new revisions to another place. The one of the configuration is not touched.
fn new_lock(
    place: &Place,
    updates: &BTreeMap<String, String>,
    cancel: &Cancel,
    reader: &mut Reader,
) -> Result<String> {
    let inputs = lock::read(&place.lock()).unwrap_or_default();
    let path = paths::cache_dir().join(format!("lock-{}.json", std::process::id()));
    fs::create_dir_all(paths::cache_dir())?;
    let mut command = place.nix(&["flake", "lock", "--output-lock-file"]);
    command.arg(&path);
    for (name, revision) in updates {
        let input = inputs.iter().find(|input| input.name == *name);
        let source = input.and_then(|input| input.origin.at(revision));
        let source = source.with_context(|| format!("{name} cannot be updated"))?;
        command.args(["--override-input", name, &source]);
    }
    nixlog::follow(command, cancel, reader)?;
    // Without any change, Nix does not write a file.
    let text = fs::read_to_string(&path).or_else(|_| fs::read_to_string(place.lock()))?;
    let _ = fs::remove_file(&path);
    Ok(text)
}

/// Finds out what an update would download and build. The answer is kept, so the real update can go on from there.
pub fn work_out(
    place: &Place,
    updates: &BTreeMap<String, String>,
    live: &Live,
    cancel: &Cancel,
    shows_tiles: bool,
) -> Result<(Worked, String)> {
    let mut reader = Reader::new(live).without_tiles();
    let lock_text = new_lock(place, updates, cancel, &mut reader)?;
    if !updates.is_empty() {
        live.result(if updates.len() == 1 {
            "1 source".into()
        } else {
            format!("{} sources", updates.len())
        });
    }
    let key = {
        let mut hasher = DefaultHasher::new();
        (place.fingerprint(), &lock_text).hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    };
    live.step(WORK_OUT, "Working out the new system");
    live.result("Known already");
    let known: Option<Worked> = place::recall(&worked_file(&key));
    let mut worked = match known.filter(|worked| Path::new(&worked.recipe).exists()) {
        Some(worked) => worked,
        None => {
            let counted = place::cache("files.json");
            let lock_file = paths::cache_dir().join(format!("used-{key}.json"));
            util::write_atomic(&lock_file, lock_text.as_bytes(), 0o600)?;
            let mut command = place.nix(&["eval", "--raw", "--verbose", "--no-write-lock-file"]);
            command.arg("--reference-lock-file").arg(&lock_file);
            command.arg(format!("{}.drvPath", place.system()));
            let mut reader = Reader::new(live).without_tiles();
            reader.files_expected = place::recall(&counted).unwrap_or(5000);
            reader.failure.known.folder.clone_from(&place.folder);
            let recipe = nixlog::follow(command, cancel, &mut reader);
            let _ = fs::remove_file(&lock_file);
            let recipe = recipe?;
            live.result(format!("{} files", nixlog::figure(reader.files)));
            // Without new files there was an old answer, and that says nothing about how long it takes.
            if reader.files > 500 {
                let _ = place::remember(&counted, &reader.files);
            }
            Worked {
                key: key.clone(),
                recipe: recipe.trim().to_string(),
                notes: reader.failure.notes(),
                ..Worked::default()
            }
        }
    };
    if !worked.recipe.ends_with(".drv") {
        bail!("Nix did not say how to build the system");
    }
    // What is in the store can have changed since, so this is asked every time. It is quick.
    live.now("Finding out what is missing");
    let plan = dry_run(&format!("{}^out", worked.recipe), live, cancel, shows_tiles)?;
    (worked.builds, worked.fetches) = (plan.builds, plan.fetches);
    (worked.download, worked.unpacked) = (plan.download, plan.unpacked);
    forget_worked();
    place::remember(&worked_file(&key), &worked)?;
    Ok((worked, lock_text))
}

/// Asks what is missing for some outputs of a recipe.
pub(super) fn dry_run(target: &str, live: &Live, cancel: &Cancel, shows_tiles: bool) -> Result<Plan> {
    let mut reader = Reader::new(live);
    if !shows_tiles {
        reader = reader.without_tiles();
    }
    let command = run::nix(&["build", "--dry-run", "--no-link", target]);
    nixlog::follow(command, cancel, &mut reader)?;
    Ok(reader.plan)
}

/// Only the last few answers are of any use.
fn forget_worked() {
    let mut files: Vec<_> = fs::read_dir(paths::cache_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("worked-"))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    files.sort();
    for (_, path) in files.iter().rev().skip(5) {
        let _ = fs::remove_file(path);
    }
}

/// Builds what was ordered. If that does not work, everything is as it was before, also a system that still waits.
pub fn prepare(order: &Order, live: &Live, cancel: &Cancel) -> Result<Prepared> {
    live.step(LOOK_UP, "Looking at the configuration");
    order.place.check_conflicts()?;
    let waiting = Prepared::recall().and_then(|waiting| waiting.edit);
    if let Some(edit) = &waiting {
        edit.undo()?;
    }
    let result = change_and_build(order, live, cancel);
    if result.is_err()
        && let Some(edit) = waiting
    {
        edit.redo()?;
    }
    result
}

fn change_and_build(order: &Order, live: &Live, cancel: &Cancel) -> Result<Prepared> {
    let mut files = lists::plan(&order.place, &order.programs)?;
    if !order.switches.is_empty() {
        files.push(switches::plan(&order.place, &order.switches)?);
    }
    let edit = Edit::make(files)?;
    let missing = order.place.unknown_files();
    let warnings = missing.iter().take(3).map(|file| format!("{file} is not in Git, so Nix does not see it"));
    let result = build(order, edit.clone(), warnings.collect(), live, cancel);
    if result.is_err()
        && let Some(edit) = edit
    {
        edit.undo()?;
    }
    result
}

fn build(
    order: &Order,
    edit: Option<Edit>,
    mut warnings: Vec<String>,
    live: &Live,
    cancel: &Cancel,
) -> Result<Prepared> {
    let place = &order.place;
    let fingerprint = place.fingerprint();
    let lock_before = fs::read_to_string(place.lock()).unwrap_or_default();
    if !order.updates.is_empty() {
        live.now("Getting the new sources");
        let inputs = lock::read(&place.lock()).unwrap_or_default();
        for (name, revision) in &order.updates {
            let old = inputs.iter().find(|input| input.name == *name).map(|input| input.revision.clone());
            let short = |text: &str| text.get(..7).unwrap_or(text).to_string();
            // The arrow stands in one column, also below a source that had no revision.
            live.line(name, format!("{:>7} → {}", short(&old.unwrap_or_default()), short(revision)));
        }
    }
    let (worked, lock_after) = work_out(place, &order.updates, live, cancel, true)?;

    live.step(BUILD, "Starting");
    let link = result_link();
    fs::create_dir_all(paths::state_dir())?;
    let mut command = run::nix(&["build", "--print-build-logs", "--out-link"]);
    command.arg(&link).arg(format!("{}^out", worked.recipe));
    let mut reader = Reader::new(live);
    nixlog::follow(command, cancel, &mut reader)?;
    let count = reader.plan.fetches.len().max(live.lock().items.len());
    live.result(match count {
        0 => "Everything was there".into(),
        1 => "1 package".into(),
        _ => format!("{} packages", nixlog::figure(count)),
    });
    let system = store::target(&link).context("The new system is missing")?;

    live.step(COMPARE, "Comparing it with the running system");
    let running = store::target(generations::RUNNING).unwrap_or_default();
    for (name, path) in [("Running", &running), ("New", &system)] {
        live.line(name, store::split_name(path).1);
    }
    warnings.extend(lists::left_out(&system));
    warnings.extend(worked.notes.iter().take(NOTES).cloned());
    if worked.notes.len() > NOTES {
        warnings.push(format!("The configuration warns about {} more things", worked.notes.len() - NOTES));
    }
    let changes = if running.is_empty() || running == system {
        Changes::default()
    } else {
        store::compare(&running, &system).unwrap_or_default()
    };
    let is_new = |change: &&store::Change| change.kind != store::Kind::Rebuilt;
    live.result(match changes.list.iter().filter(is_new).count() {
        0 => "Nothing new".into(),
        1 => "1 change".into(),
        count => format!("{} changes", nixlog::figure(count)),
    });
    let is_same = running == system
        && store::target(Path::new(generations::PROFILES).join("system")).as_ref() == Some(&system);
    let prepared = Prepared {
        needs_restart: !is_same && (generations::needs_restart(&system) || must_restart(&running, &system)),
        is_same,
        system,
        folder: place.folder.clone(),
        host: place.host.clone(),
        created: check::now(),
        updated: order.updates.keys().cloned().collect(),
        switches: order.switches.clone(),
        programs: order.programs.clone(),
        changes,
        warnings,
        lock_before,
        lock_after,
        edit,
        fingerprint,
    };
    place::remember(&prepared_file(), &prepared)?;
    Ok(prepared)
}

/// NixOS names parts that must not be replaced while the system runs, such as the message bus.
fn must_restart(running: &str, system: &str) -> bool {
    let read = |path: &str| -> BTreeMap<String, serde_json::Value> {
        place::recall(&Path::new(path).join("switch-inhibitors")).unwrap_or_default()
    };
    let (old, new) = (read(running), read(system));
    let blocks = !old.is_empty() && old != new;
    let interface = |path: &str| fs::read_to_string(Path::new(path).join("init-interface-version")).ok();
    blocks || (!running.is_empty() && interface(running) != interface(system))
}

impl Prepared {
    /// A system that was built earlier and still waits.
    pub fn recall() -> Option<Self> {
        let prepared: Self = place::recall(&prepared_file())?;
        Path::new(&prepared.system).exists().then_some(prepared)
    }

    fn place(&self) -> Place {
        Place { folder: self.folder.clone(), host: self.host.clone() }
    }

    /// The sources that are new in it: name, and the revision before and after.
    pub fn sources(&self) -> Vec<(String, String, String)> {
        let read = |text: &str| lock::parse(text).unwrap_or_default();
        let (before, after) = (read(&self.lock_before), read(&self.lock_after));
        let revision = |inputs: &[lock::Input], name: &str| {
            let input = inputs.iter().find(|input| input.name == name);
            input.map(|input| input.revision.clone()).unwrap_or_default()
        };
        let with_revisions = |name: &String| (name.clone(), revision(&before, name), revision(&after, name));
        self.updated.iter().map(with_revisions).collect()
    }

    /// Whether the configuration is still the one this was built from.
    pub fn is_current(&self) -> bool {
        let lock = fs::read_to_string(self.place().lock()).unwrap_or_default();
        self.place().fingerprint() == self.fingerprint
            && (lock == self.lock_before || lock == self.lock_after)
    }

    /// Switches it on, now or with the next restart.
    pub fn activate(
        &self,
        now: bool,
        live: &Live,
        cancel: &Cancel,
        on_ready: impl Fn(),
    ) -> Result<root::Done> {
        live.step(PASSWORD, "Waiting for the password");
        if !self.is_current() {
            return Err(super::explain::Problem::new(
                "The configuration has changed in the meantime",
                "This version was built from an older one. Build it again to go on.",
            )
            .into());
        }
        let action = if now { "switch" } else { "boot" };
        let ready = || {
            live.step(SWITCH, "Getting ready");
            on_ready();
        };
        root::run(&["activate", &self.system, action], live, cancel, ready, || self.keep())
    }

    /// Puts the new lock file into the configuration. From then on this version is what the configuration says.
    pub fn keep(&self) -> Result<()> {
        let lock = self.place().lock();
        if self.lock_after != self.lock_before {
            keep_lock(self.lock_before.as_bytes())?;
            util::write_atomic(&fs::canonicalize(&lock).unwrap_or(lock), self.lock_after.as_bytes(), 0o644)?;
        }
        Edit::keep()?;
        self.forget();
        Ok(())
    }

    /// Throws it away and takes back what was changed for it. It is gone even if a file cannot be written. What is left
    /// of it is taken back with the next start.
    pub fn discard(&self) -> Result<()> {
        self.forget();
        self.edit.as_ref().map_or(Ok(()), Edit::undo)
    }

    fn forget(&self) {
        let _ = fs::remove_file(prepared_file());
        let _ = fs::remove_file(result_link());
    }
}

/// Files that were changed for something that was never built, because the program or the computer stopped.
pub fn clean_up() {
    if let Some(edit) = Edit::left_over()
        && Prepared::recall().is_none_or(|prepared| prepared.edit.as_ref() != Some(&edit))
    {
        let _ = edit.undo();
    }
}

/// Keeps a copy of a lock file, in case somebody wants to go back to it.
pub fn keep_lock(text: &[u8]) -> Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    let folder = paths::state_dir().join("locks");
    util::write_atomic(&folder.join(format!("flake-{}.lock", check::now())), text, 0o600)?;
    let mut kept: Vec<PathBuf> = fs::read_dir(&folder)?.flatten().map(|entry| entry.path()).collect();
    kept.sort();
    for path in kept.iter().rev().skip(KEPT_LOCKS) {
        let _ = fs::remove_file(path);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{lists::Action, switches::Value, *};

    fn lock(revision: &str) -> String {
        let node = format!(
            r#"{{ "locked": {{ "type": "github", "owner": "o", "repo": "r", "rev": "{revision}" }},
                "original": {{ "type": "github", "owner": "o", "repo": "r" }} }}"#
        );
        format!(
            r#"{{ "nodes": {{ "root": {{ "inputs": {{ "a": "a" }} }}, "a": {node} }}, "root": "root", "version": 7 }}"#
        )
    }

    #[test]
    fn a_new_system_includes_the_one_that_waits() {
        let change = |name: &str, action| Change { list: "packages.toml".into(), name: name.into(), action };
        let add = |name| change(name, Action::Add { category: "Media".into(), is_on: true });
        let switches = |list: &[(&str, bool)]| -> Values {
            list.iter().map(|(name, is_on)| (name.to_string(), Value::Switch(*is_on))).collect()
        };
        let waiting = Prepared {
            updated: vec!["a".into()],
            switches: switches(&[("steam", true), ("podman", true)]),
            programs: vec![add("mpv"), add("vlc")],
            lock_before: lock("old"),
            lock_after: lock("new"),
            ..Prepared::default()
        };
        let mut order = Order {
            switches: switches(&[("podman", false)]),
            programs: vec![add("vlc"), change("mpv", Action::Remove)],
            ..Order::default()
        };
        order.include(&waiting);
        assert_eq!(order.updates, BTreeMap::from([("a".to_string(), "new".to_string())]));
        assert_eq!(order.switches, switches(&[("steam", true), ("podman", false)]));
        assert_eq!(order.programs, [add("mpv"), add("vlc"), change("mpv", Action::Remove)]);

        // Whoever chooses sources means just these.
        let chosen = BTreeMap::from([("b".to_string(), "1".to_string())]);
        let mut order = Order { updates: chosen.clone(), ..Order::default() };
        order.include(&waiting);
        assert_eq!((order.updates, order.programs.len()), (chosen, 2));

        let mut elsewhere =
            Order { place: Place { host: "other".into(), ..Place::default() }, ..Order::default() };
        elsewhere.include(&waiting);
        assert_eq!(elsewhere.updates, BTreeMap::new());
    }
}
