//! Builds a new version of the system next to the running one. Nothing changes until it is switched on: the new lock
//! file lies beside the program's own files, and only goes into the configuration together with the switch.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use super::{
    ahead::{self, Ask},
    changed::Changed,
    check,
    edit::{Edit, Rewrite},
    explain::Problem,
    generations,
    known::{self, Known},
    lists::{self, Change},
    live::Live,
    lock,
    marked::{self, Texts},
    nixlog::{self, Plan, Reader},
    place::{self, Place},
    preview,
    reading::Reading,
    root, run,
    store::{self, Changes},
    switches::{self, Switches, Value, Values},
    without::{self, Scene},
};
use crate::{
    paths, util,
    util::{Cancel, Cancelled, Fingerprint},
};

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
        // Whoever tries the same job again has them already.
        if !self.programs.starts_with(&waiting.programs) {
            self.programs.splice(..0, waiting.programs.iter().cloned());
        }
    }

    /// Leaves out what the waiting system has changed in these files. They still say it, because somebody else has
    /// changed them as well and nothing was taken back.
    fn leave_out(&mut self, waiting: &Prepared, files: &[String]) {
        let is_left = |path: &Path| files.contains(&paths::display(path));
        let is_same = |key: &String, value: &Value| waiting.switches.get(key) == Some(value);
        if self.switches.iter().any(|(key, value)| is_same(key, value)) {
            let known = Switches::find(&self.place);
            let is_there = |key: &String| match known.get(key) {
                Some(one) => marked::locate(&self.place, &one.file).is_ok_and(|path| is_left(&path)),
                // Somebody has taken the line out.
                None => known.is_complete(),
            };
            self.switches.retain(|key, value| !is_same(key, value) || !is_there(key));
        }
        if self.programs.starts_with(&waiting.programs) {
            let own = self.programs.split_off(waiting.programs.len());
            let is_there =
                |change: &Change| marked::locate(&self.place, &change.list).is_ok_and(|path| is_left(&path));
            self.programs.retain(|change| !is_there(change));
            self.programs.extend(own);
        }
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
    /// Servers that did not answer when this was asked.
    #[serde(skip)]
    pub(super) silent: BTreeSet<String>,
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
        let source = source.ok_or_else(|| {
            Problem::new(format!("{name} cannot be updated"), "Look at its address in flake.nix.")
                .because("Either flake.lock does not know it, or its address names one version only.")
                .after_change()
        })?;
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
    let old_lock = fs::read_to_string(place.lock()).unwrap_or_default();
    suspect(&mut reader, &old_lock, updates);
    let lock_text = new_lock(place, updates, cancel, &mut reader)?;
    if !updates.is_empty() {
        live.result(if updates.len() == 1 {
            "1 source".into()
        } else {
            format!("{} sources", updates.len())
        });
    }
    let key = Fingerprint::default().with(place.fingerprint()).with(&lock_text).to_string();
    live.step(WORK_OUT, "Working out the new system");
    live.result("Known already");
    let known: Option<Worked> = place::recall(&worked_file(&key));
    let mut worked = match known.filter(|worked| Path::new(&worked.recipe).exists()) {
        Some(worked) => worked,
        None => {
            let counted = place::cache("reading.json");
            let lock_file = paths::cache_dir().join(format!("used-{key}.json"));
            util::write_atomic(&lock_file, lock_text.as_bytes(), 0o600)?;
            let mut command = place.nix(&["eval", "--raw", "--verbose", "--no-write-lock-file"]);
            command.arg("--reference-lock-file").arg(&lock_file);
            command.arg(format!("{}.drvPath", place.system()));
            let mut reader = Reader::new(live).without_tiles();
            live.lock().reading = Reading::new(place::recall(&counted).unwrap_or_default());
            reader.failure.known.folder.clone_from(&place.folder);
            suspect(&mut reader, &lock_text, updates);
            let recipe = nixlog::follow(command, cancel, &mut reader);
            let _ = fs::remove_file(&lock_file);
            let scene = Scene { place, lock: &lock_text, live, cancel };
            let recipe = recipe.map_err(|error| without::find(error, &reader.clues, None, &scene))?;
            let (files, counts) = {
                let state = live.lock();
                (state.reading.all(), state.reading.counts())
            };
            live.result(format!("{} files", nixlog::figure(files)));
            // Without new files there was an old answer, and that says nothing about how long it takes.
            if files > 500 {
                let _ = place::remember(&counted, &counts);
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
    (worked.download, worked.unpacked, worked.silent) = (plan.download, plan.unpacked, plan.silent);
    forget_worked();
    // Without it, the next time only takes longer.
    let _ = place::remember(&worked_file(&key), &worked);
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
    Ok(Plan { silent: reader.failure.silent_servers(), ..reader.plan })
}

/// Lets a failure name the source that brought it.
fn suspect(reader: &mut Reader, lock_text: &str, updates: &BTreeMap<String, String>) {
    reader.failure.inputs = lock::parse(lock_text).unwrap_or_default();
    reader.failure.updated = updates.keys().cloned().collect();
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

/// Builds what was ordered. If that does not work, everything is as it was before, also a system that still waits. `ask`
/// decides about what speaks against it.
pub fn prepare(order: &Order, ask: Ask, live: &Live, cancel: &Cancel) -> Result<Prepared> {
    live.step(LOOK_UP, "Looking at the configuration");
    name_sources(order, live);
    order.place.check_conflicts()?;
    ahead::look(order, ask)?;
    let waiting = Prepared::recall().unwrap_or_default();
    // What others have changed in the meantime.
    let mut others = Vec::new();
    let result = take_back(&waiting, live).and_then(|files| {
        let mut order = order.clone();
        order.leave_out(&waiting, &files);
        others = files;
        change_and_build(&order, &others, ask, live, cancel)
    });
    result.or_else(|error| {
        restore(error, live, || {
            let mut files = put_back(waiting.edit.as_ref())?;
            files.retain(|file| !others.contains(file));
            Ok(files)
        })
    })
}

/// Takes back what is in the files of the configuration for something else: a system that still waits, and what could
/// not be taken back the last time.
fn take_back(waiting: &Prepared, live: &Live) -> Result<Vec<String>> {
    let edits = [unfinished(waiting.edit.as_ref()), waiting.edit.clone()];
    let mut others = Vec::new();
    for edit in edits.iter().flatten() {
        live.lock().changed = Changed::Configuration;
        others.extend(edit.undo()?);
    }
    others.sort();
    others.dedup();
    Ok(others)
}

/// Takes back what was changed for a build that has no end, and brings back what still waits.
fn put_back(waiting: Option<&Edit>) -> Result<Vec<String>> {
    let mut others = unfinished(waiting).map_or(Ok(Vec::new()), |edit| edit.undo())?;
    if let Some(edit) = waiting {
        others.extend(edit.redo()?);
    }
    others.sort();
    others.dedup();
    Ok(others)
}

/// Says at once which sources will be new.
fn name_sources(order: &Order, live: &Live) {
    if order.updates.is_empty() {
        return;
    }
    let inputs = lock::read(&order.place.lock()).unwrap_or_default();
    for (name, revision) in &order.updates {
        let old = inputs.iter().find(|input| input.name == *name).map(|input| input.revision.clone());
        let short = |text: &str| text.get(..7).unwrap_or(text).to_string();
        // The arrow stands in one column, also below a source that had no revision.
        live.line(name, format!("{:>7} → {}", short(&old.unwrap_or_default()), short(revision)));
    }
}

fn change_and_build(
    order: &Order,
    others: &[String],
    ask: Ask,
    live: &Live,
    cancel: &Cancel,
) -> Result<Prepared> {
    let edit = Edit::make(plan(&order.place, &order.programs, &order.switches)?)?;
    if edit.is_some() {
        live.lock().changed = Changed::Configuration;
    }
    let mut unseen = order.place.missing_files();
    let unknown = order.place.unknown_files();
    unseen.extend(unknown.into_iter().filter(|file| !unseen.contains(file)).collect::<Vec<_>>());
    let unseen = unseen.iter().take(3).map(|file| format!("{file} is not in Git, so Nix does not see it"));
    let left = Some(others).filter(|others| !others.is_empty()).map(left_alone);
    build(order, edit, left.into_iter().chain(unseen).collect(), ask, live, cancel)
}

/// Works out all files of the configuration with these changes, but does not write them yet.
pub fn plan(place: &Place, programs: &[Change], switches: &Values) -> Result<Vec<Rewrite>> {
    let mut texts = Texts::default();
    lists::change(place, programs, &mut texts)?;
    switches::change(place, switches, &mut texts)?;
    Ok(texts.files())
}

/// Writes these changes into the configuration, and builds nothing.
pub fn write(place: &Place, programs: &[Change], switches: &Values) -> Result<()> {
    if Prepared::recall().is_some() {
        // It has changes of its own, and discarding it takes these back.
        let problem = Problem::new("A new system still waits", "Switch to it or discard it first.");
        return Err(problem.into());
    }
    let others = put_back(None)?;
    if !others.is_empty() {
        bail!(left_alone(&others));
    }
    Edit::make(plan(place, programs, switches)?)?;
    Edit::keep()
}

/// What to say about files that were not put back.
fn left_alone(files: &[String]) -> String {
    format!("Somebody has changed {} in the meantime, and that stays as it is.", known::names(files))
}

/// Puts the configuration back in order after something else did not work. That stays the reason, and only what is not in
/// order is added to it.
fn restore<T>(error: anyhow::Error, live: &Live, back: impl FnOnce() -> Result<Vec<String>>) -> Result<T> {
    let left = match back() {
        Ok(others) if others.is_empty() => {
            live.lock().changed = Changed::Nothing;
            return Err(error);
        }
        Ok(others) => left_alone(&others),
        Err(left) => {
            format!("The configuration could not be put back: {left:#}. The next build tries it again.")
        }
    };
    live.lock().changed = Changed::Configuration;
    let mut problem = if error.is::<Cancelled>() {
        Problem::new("Stopped, but not everything is as before", "Look at this file before you build again.")
    } else {
        Problem::of(&error)
    };
    problem.reason = format!("{} {left}", problem.reason).trim_start().to_string();
    Err(problem.into())
}

fn build(
    order: &Order,
    edit: Option<Edit>,
    mut warnings: Vec<String>,
    ask: Ask,
    live: &Live,
    cancel: &Cancel,
) -> Result<Prepared> {
    let place = &order.place;
    let fingerprint = place.fingerprint();
    let lock_before = fs::read_to_string(place.lock()).unwrap_or_default();
    if !order.updates.is_empty() {
        live.now("Getting the new sources");
    }
    let (worked, lock_after) = work_out(place, &order.updates, live, cancel, true)?;
    if lock_after != lock_before {
        ahead::can_write(&place.lock())?;
    }
    if let Some(question) = ahead::room(worked.unpacked) {
        question.put(ask)?;
    }
    let built_here = preview::built_here(&worked.builds);
    warnings.extend(ahead::without_servers(&worked.silent, &built_here, &Known::here(), ask)?);

    live.step(BUILD, "Starting");
    let link = result_link();
    fs::create_dir_all(paths::state_dir())?;
    let mut command = run::nix(&["build", "--print-build-logs", "--out-link"]);
    command.arg(&link).arg(format!("{}^out", worked.recipe));
    let mut reader = Reader::new(live);
    reader.failure.known.folder.clone_from(&place.folder);
    suspect(&mut reader, &lock_after, &order.updates);
    let scene = Scene { place, lock: &lock_after, live, cancel };
    nixlog::follow(command, cancel, &mut reader)
        .map_err(|error| without::find(error, &reader.clues, Some(&worked), &scene))?;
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
    warnings.extend(worked.notes.iter().take(NOTES).cloned());
    if worked.notes.len() > NOTES {
        warnings.push(format!("The configuration warns about {} more things", worked.notes.len() - NOTES));
    }
    let changes = if running.is_empty() || running == system {
        Changes::default()
    } else {
        store::compare(&running, &system).unwrap_or_else(|_| {
            warnings.push(
                "It could not be compared with the running system, so this does not show what is new".into(),
            );
            Changes::default()
        })
    };
    let is_new = |change: &&store::Change| change.kind != store::Kind::Rebuilt;
    live.result(match changes.list.iter().filter(is_new).count() {
        0 => "Nothing new".into(),
        1 => "1 change".into(),
        count => format!("{} changes", nixlog::figure(count)),
    });
    warnings.extend(ahead::boot_warning(Path::new(&system)));
    let is_same = running == system
        && store::target(Path::new(generations::PROFILES).join("system")).as_ref() == Some(&system);
    let mut prepared = Prepared {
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
    if let Err(error) = place::remember(&prepared_file(), &prepared) {
        // An older one would come back in its place.
        let _ = fs::remove_file(prepared_file());
        let text = format!("This system is forgotten when the program ends: {error:#}");
        prepared.warnings.push(text);
    }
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

    /// Whether somebody can do something with it. A build that led to the running system changes nothing, and without new
    /// sources there is nothing to keep of it either.
    pub fn is_worth_keeping(&self) -> bool {
        !self.is_same || !self.updated.is_empty() || self.edit.is_some()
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
        self.check_current()?;
        if self.lock_after != self.lock_before {
            ahead::can_write(&self.place().lock())?;
        }
        let action = if now { "switch" } else { "boot" };
        let ready = || {
            live.step(SWITCH, "Getting ready");
            on_ready();
        };
        root::run(&["activate", &self.system, action], live, cancel, ready, || self.take_over())
    }

    fn check_current(&self) -> Result<(), Problem> {
        if self.is_current() {
            return Ok(());
        }
        let problem =
            Problem::new("The configuration has changed in the meantime", "Build it again to go on.");
        Err(problem.because("This system was built from an older version of it.").after_change())
    }

    /// Keeps the new sources of a system that is the same as the running one.
    pub fn keep(&self) -> Result<()> {
        self.check_current()?;
        self.take_over()
    }

    /// Puts the new lock file into the configuration. From then on this version is what the configuration says.
    fn take_over(&self) -> Result<()> {
        let written = write_lock(&self.place().lock(), &self.lock_before, &self.lock_after)?;
        Edit::keep()?;
        self.forget();
        if written {
            return Ok(());
        }
        let problem =
            Problem::new("flake.lock has changed in the meantime", "Look at it, then build once more.");
        Err(problem.because("Somebody else has written it, so it stays as it is.").after_change().into())
    }

    /// Throws it away and takes back what was changed for it. It is gone even if a file cannot be written. What is left
    /// of it is taken back with the next start.
    ///
    /// The answer names the files that stay as they are, because somebody has changed them since.
    pub fn discard(&self) -> Result<Vec<String>> {
        self.forget();
        self.edit.as_ref().map_or(Ok(Vec::new()), Edit::undo)
    }

    /// Whether the system starts with it already, and the configuration still is the one it was built from.
    fn has_taken_over(&self) -> bool {
        let next = store::target(Path::new(generations::PROFILES).join("system"));
        !self.is_same && next.as_ref() == Some(&self.system) && self.is_current()
    }

    pub fn forget(&self) {
        let _ = fs::remove_file(prepared_file());
        let _ = fs::remove_file(result_link());
    }
}

/// Finishes what was in the middle of something when the program or the computer stopped.
pub fn clean_up() -> Result<()> {
    let waiting = Prepared::recall();
    if let Some(prepared) = waiting.as_ref().filter(|prepared| prepared.has_taken_over()) {
        // It was switched on, but nobody was there any more to write that down.
        return prepared.take_over();
    }
    let edit = waiting.and_then(|prepared| prepared.edit);
    // As long as the note is about what waits, nothing was in the middle of something. Otherwise files were changed for
    // something that was never built, and what waits is only complete with its own changes.
    if Edit::left_over() == edit {
        return Ok(());
    }
    let others = put_back(edit.as_ref())?;
    if others.is_empty() { Ok(()) } else { Err(anyhow!(left_alone(&others))) }
}

/// Whether files of the configuration are not as they were before a build that has no end.
pub(super) fn has_leftovers() -> bool {
    unfinished(Prepared::recall().and_then(|prepared| prepared.edit).as_ref()).is_some()
}

/// What a build has changed whose system waits, if it began at this time or later.
pub(super) fn finished_since(started: i64) -> Option<Changed> {
    let prepared = Prepared::recall().filter(|prepared| prepared.created >= started)?;
    Some(if prepared.edit.is_some() { Changed::Configuration } else { Changed::Nothing })
}

fn unfinished(waiting: Option<&Edit>) -> Option<Edit> {
    Edit::left_over().filter(|edit| Some(edit) != waiting)
}

/// Writes a new lock file and keeps the old one. If somebody else has written one in the meantime, that stays and the
/// new one is kept.
fn write_lock(path: &Path, before: &str, after: &str) -> Result<bool> {
    let now = fs::read_to_string(path).unwrap_or_default();
    if before == after || now == after {
        return Ok(true);
    }
    if now != before {
        keep_lock(after.as_bytes())?;
        return Ok(false);
    }
    keep_lock(before.as_bytes())?;
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    util::write_atomic(&path, after.as_bytes(), 0o644)?;
    Ok(true)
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
    use std::process::Command;

    use super::{
        super::{
            changed::Snapshot,
            history::{End, History},
        },
        lists::{Action, Form},
        *,
    };
    use crate::util::Scratch;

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
    fn the_first_reason_stays_if_nothing_can_be_put_back() {
        let live = Live::default();
        live.has_changed(Changed::Configuration);
        let error = || anyhow::Error::from(Problem::new("vlc does not build", "Wait.").because("It broke."));
        let same = restore::<()>(error(), &live, || Ok(Vec::new())).unwrap_err();
        assert_eq!(Problem::of(&same).reason, "It broke.");
        assert_eq!(live.lock().changed, Changed::Nothing);

        let others = || Ok(vec!["host.nix".to_string()]);
        let problem = Problem::of(&restore::<()>(error(), &live, others).unwrap_err());
        assert_eq!(problem.title, "vlc does not build");
        let left = "Somebody has changed host.nix in the meantime, and that stays as it is.";
        assert_eq!(problem.reason, format!("It broke. {left}"));
        assert_eq!(live.lock().changed, Changed::Configuration);

        // Somebody who has pressed "Stop" has to know it as well.
        let stopped = restore::<()>(Cancelled.into(), &live, others).unwrap_err();
        assert_eq!(Problem::of(&stopped).reason, left);
        assert!(restore::<()>(Cancelled.into(), &live, || Ok(Vec::new())).unwrap_err().is::<Cancelled>());
    }

    #[test]
    fn a_new_system_includes_the_one_that_waits() {
        let change = |name: &str, action| Change { list: "programs.nix".into(), name: name.into(), action };
        let add =
            |name| change(name, Action::Add { category: "Media".into(), is_on: true, form: Form::default() });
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
            programs: vec![change("mpv", Action::Remove)],
            ..Order::default()
        };
        order.include(&waiting);
        // The second time is somebody who tries the same job again.
        order.include(&waiting);
        assert_eq!(order.updates, BTreeMap::from([("a".to_string(), "new".to_string())]));
        assert_eq!(order.switches, switches(&[("steam", true), ("podman", false)]));
        assert_eq!(order.programs, [add("mpv"), add("vlc"), change("mpv", Action::Remove)]);

        // Whoever takes something back and wants it after all gets it.
        let there_and_back = vec![add("gimp"), change("gimp", Action::Remove)];
        let mut order = Order { programs: vec![add("gimp")], ..Order::default() };
        order.include(&Prepared { programs: there_and_back.clone(), ..Prepared::default() });
        assert_eq!(order.programs, [there_and_back, vec![add("gimp")]].concat());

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

    /// Set for a process with one test and a home of its own.
    const ALONE: &str = "NIX_MANAGER_TEST_ALONE";

    fn is_alone() -> bool {
        std::env::var_os(ALONE).is_some()
    }

    /// Runs one of the tests below in such a process, because it needs files that there is only one of.
    fn alone(name: &str) {
        let home = Scratch::new(name);
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "--nocapture", &format!("engine::prepare::tests::{name}")])
            .env(ALONE, "1")
            .envs(["HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME"].map(|name| (name, &home.0)))
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{text}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"), "{text}");
    }

    const LIST: &str = "# nix-manager: programs\n{ pkgs, ... }:\n{\n  environment.systemPackages = with pkgs; [\n    # Media\n    mpv\n  ];\n}\n";
    const FEATURES: &str =
        "# nix-manager: switches\n{\n  my.steam.enable = false;\n  my.podman.enable = false;\n}\n";

    /// A configuration that no system can be built from.
    fn configuration() -> Place {
        let place = Place { folder: paths::state_dir().join("nixos"), host: "desk".into() };
        fs::create_dir_all(place.folder.join("hosts/desk")).unwrap();
        fs::write(place.folder.join("flake.nix"), "{ a = ./hosts/desk/features.nix; }").unwrap();
        fs::write(place.folder.join("programs.nix"), LIST).unwrap();
        fs::write(place.lock(), lock("old")).unwrap();
        fs::write(features(&place), FEATURES).unwrap();
        place
    }

    fn features(place: &Place) -> PathBuf {
        place.folder.join("hosts/desk/features.nix")
    }

    fn turn_on(name: &str) -> Values {
        Values::from([(format!("my.{name}.enable"), Value::Switch(true))])
    }

    fn turned_on(place: &Place, name: &str) -> Vec<Rewrite> {
        plan(place, &[], &turn_on(name)).unwrap()
    }

    fn fail(order: &Order) -> (Problem, Changed) {
        let live = Live::new(&STEPS);
        let error = prepare(order, &|_| true, &live, &Cancel::default()).unwrap_err();
        let changed = live.lock().changed;
        (Problem::of(&error), changed)
    }

    #[test]
    fn what_somebody_wrote_while_a_system_waits_stays() {
        alone("a_waiting_system_and_an_edit_by_hand");
    }

    #[test]
    fn a_waiting_system_and_an_edit_by_hand() {
        if !is_alone() {
            return;
        }
        let place = configuration();
        let list = place.folder.join("programs.nix");
        let with_vlc = LIST.replace("mpv\n", "mpv\n    vlc\n");
        let by_hand = with_vlc.replace("mpv\n", "mpv # mine\n");
        let mut files = turned_on(&place, "steam");
        files.push(Rewrite { path: list.clone(), before: LIST.into(), after: with_vlc });
        let action = Action::Add { category: "Media".into(), is_on: true, form: Form::default() };
        let waiting = Prepared {
            system: "/".into(),
            folder: place.folder.clone(),
            host: place.host.clone(),
            switches: turn_on("steam"),
            programs: vec![Change { list: "programs.nix".into(), name: "vlc".into(), action }],
            edit: Edit::make(files).unwrap(),
            ..Prepared::default()
        };
        place::remember(&prepared_file(), &waiting).unwrap();
        let with_steam = fs::read_to_string(features(&place)).unwrap();
        assert_ne!(with_steam, FEATURES);
        fs::write(&list, &by_hand).unwrap();

        // The list says it already, so it is not written once more.
        let mut order = Order { place: place.clone(), switches: turn_on("podman"), ..Order::default() };
        order.include(&waiting);
        let mut left = order.clone();
        left.leave_out(&waiting, &[paths::display(&list)]);
        assert_eq!((left.programs.len(), left.switches.len()), (0, 2));
        left = order.clone();
        left.leave_out(&waiting, &[paths::display(&features(&place))]);
        assert_eq!((left.programs.len(), left.switches), (1, turn_on("podman")));

        // Nothing can be built here, and everything is as it was before.
        let (problem, changed) = fail(&order);
        assert!(!problem.title.contains("programs.nix"), "{problem:?}");
        assert_eq!(changed, Changed::Nothing);
        assert_eq!(fs::read_to_string(&list).unwrap(), by_hand);
        assert_eq!(fs::read_to_string(features(&place)).unwrap(), with_steam);
        assert_eq!(Edit::left_over(), waiting.edit);
        clean_up().unwrap();
        assert_eq!(fs::read_to_string(features(&place)).unwrap(), with_steam);
        assert_eq!(waiting.discard().unwrap(), [paths::display(&list)]);
        assert_eq!(fs::read_to_string(features(&place)).unwrap(), FEATURES);
    }

    #[test]
    fn changes_can_be_written_without_a_build() {
        alone("a_change_that_is_only_written");
    }

    #[test]
    fn a_change_that_is_only_written() {
        if !is_alone() {
            return;
        }
        let place = configuration();
        // Something from a build that has no end is taken back first.
        Edit::make(turned_on(&place, "podman")).unwrap();
        write(&place, &[], &turn_on("steam")).unwrap();
        let written = fs::read_to_string(features(&place)).unwrap();
        assert_eq!(written, FEATURES.replace("steam.enable = false", "steam.enable = true"));
        clean_up().unwrap();
        assert_eq!(fs::read_to_string(features(&place)).unwrap(), written);

        place::remember(&prepared_file(), &Prepared { system: "/".into(), ..Prepared::default() }).unwrap();
        let error = write(&place, &[], &turn_on("podman")).unwrap_err();
        assert_eq!(Problem::of(&error).title, "A new system still waits");
        assert_eq!(fs::read_to_string(features(&place)).unwrap(), written);
    }

    #[test]
    fn one_file_can_have_programs_and_switches() {
        let scratch = Scratch::new("both");
        let place = Place { folder: scratch.0.clone(), host: "desk".into() };
        let both = LIST.replace("  environment", "  my.steam.enable = false;\n  environment");
        fs::write(place.folder.join("flake.nix"), "{ a = ./both.nix; }").unwrap();
        fs::write(place.folder.join("both.nix"), format!("# nix-manager: switches\n{both}")).unwrap();
        let change = Change { list: "both.nix".into(), name: "mpv".into(), action: Action::Remove };
        let files = plan(&place, &[change], &turn_on("steam")).unwrap();
        assert_eq!(files.len(), 1);
        assert!(!files[0].after.contains("mpv") && files[0].after.contains("my.steam.enable = true;"));
    }

    #[test]
    fn a_build_can_be_done_without_anybody_to_say_so() {
        alone("a_waiting_system_and_a_record_without_an_end");
    }

    #[test]
    fn a_waiting_system_and_a_record_without_an_end() {
        if !is_alone() {
            return;
        }
        let place = configuration();
        let edit = Edit::make(turned_on(&place, "steam")).unwrap();
        let waiting = Prepared { system: "/".into(), created: 50, edit, ..Prepared::default() };
        place::remember(&prepared_file(), &waiting).unwrap();
        clean_up().unwrap();
        let end = |started: i64| {
            let task = r#"{"Prepare":{"updates":{},"switches":{}}}"#;
            let before = serde_json::to_string(&Snapshot::now()).unwrap();
            let record =
                format!(r#"{{"task":{task},"end":"Running","started":{started},"before":{before}}}"#);
            let folder = History::open().folder(1);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("record.json"), record).unwrap();
            let record = History::open().read(1).unwrap();
            (record.end, record.changed.unwrap())
        };
        assert_eq!(end(40), (End::Worked, Changed::Configuration));
        // This one began after that and has left nothing.
        assert_eq!(end(60), (End::CutOff, Changed::Nothing));
    }

    #[test]
    fn the_next_build_takes_back_what_is_left() {
        alone("a_build_after_one_that_was_not_taken_back");
    }

    #[test]
    fn a_build_after_one_that_was_not_taken_back() {
        if !is_alone() {
            return;
        }
        let place = configuration();
        let file = features(&place);
        // The note is there, but nobody could write the file.
        Edit::make(turned_on(&place, "steam")).unwrap().unwrap();
        let order = Order { place: place.clone(), switches: turn_on("podman"), ..Order::default() };
        assert_eq!(fail(&order).1, Changed::Nothing);
        assert_eq!((fs::read_to_string(&file).unwrap().as_str(), Edit::left_over()), (FEATURES, None));

        // As long as that does not work, nothing else is built.
        Edit::make(turned_on(&place, "steam")).unwrap().unwrap();
        let in_the_way = file.with_file_name(format!(".features.nix.{}.tmp", std::process::id()));
        fs::create_dir(&in_the_way).unwrap();
        let (problem, changed) = fail(&order);
        assert!(problem.reason.contains("could not be put back"), "{problem:?}");
        assert_eq!(changed, Changed::Configuration);
        assert!(!fs::read_to_string(&file).unwrap().contains("podman.enable = true"));
        fs::remove_dir(&in_the_way).unwrap();
        clean_up().unwrap();
        assert_eq!((fs::read_to_string(&file).unwrap().as_str(), Edit::left_over()), (FEATURES, None));
    }

    #[test]
    fn a_newer_lock_file_is_not_replaced() {
        alone("a_lock_file_of_somebody_else");
    }

    #[test]
    fn a_lock_file_of_somebody_else() {
        if !is_alone() {
            return;
        }
        let path = configuration().lock();
        let read = || fs::read_to_string(&path).unwrap();
        let kept = || {
            let files = fs::read_dir(paths::state_dir().join("locks")).unwrap().flatten();
            files.map(|file| fs::read_to_string(file.path()).unwrap()).collect::<Vec<_>>()
        };
        assert!(!write_lock(&path, &lock("older"), &lock("new")).unwrap());
        assert_eq!((read(), kept()), (lock("old"), vec![lock("new")]));
        fs::remove_dir_all(paths::state_dir().join("locks")).unwrap();
        assert!(write_lock(&path, &lock("old"), &lock("new")).unwrap());
        assert_eq!((read(), kept()), (lock("new"), vec![lock("old")]));
        // Without new sources there is nothing to write.
        assert!(write_lock(&path, &lock("old"), &lock("old")).unwrap());
        // Once is enough.
        assert!(write_lock(&path, &lock("old"), &lock("new")).unwrap());
        assert_eq!((read(), kept().len()), (lock("new"), 1));
    }
}
