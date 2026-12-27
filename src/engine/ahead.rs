//! What can be known to go wrong before anything is downloaded or built. A check that does not work itself finds nothing,
//! so it never stands in the way.

use std::{
    collections::{BTreeSet, HashSet},
    ffi::CString,
    fs,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

use super::{
    explain::{Again, Problem},
    generations,
    index::{self, Index},
    known::{self, Known},
    lists::{Change, Form, Home, Lists, State},
    lock,
    place::Place,
    prepare::Order,
    storage, store,
    without::Culprit,
};
use crate::paths;

/// Every switch holds this file for as long as it lasts, whoever has started it.
const SWITCH: &str = "/run/nixos/switch-to-configuration.lock";
/// With less room than this, not even the plans for a new system fit.
const LITTLE: u64 = 300 << 20;
/// What the program itself needs for its notes.
const NOTES: u64 = 5 << 20;
/// Building that many packages takes long enough to ask first.
const MANY: usize = 5;
/// Whoever writes one of these lets Nix build what it refuses otherwise.
const ALLOWS: [&str; 5] =
    ["permittedInsecurePackages", "allowInsecure", "allowBroken", "config.problems", "problems.handlers"];

/// Something that speaks against going on, although it can work. Somebody has to decide that.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Doubt {
    /// The configuration needs a file that Git does not know.
    Files,
    /// The disk has too little room.
    Disk,
    /// The disk with the boot menu has too little room.
    Boot,
    /// A server with packages does not answer, so all of them would be built here.
    Cache,
    /// Nixpkgs does not let anybody build a program of the lists any more.
    Programs,
}

/// A doubt in words. The answer is whether to go on anyway.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub doubt: Doubt,
    pub problem: Problem,
}

pub type Ask<'a> = &'a dyn Fn(&Question) -> bool;

impl Question {
    fn new(doubt: Doubt, problem: Problem) -> Self {
        Self { doubt, problem: Problem { again: Again::Despite(doubt), ..problem } }
    }

    /// Goes on if somebody wants that, and else ends with the problem.
    pub fn put(self, ask: Ask) -> Result<(), Problem> {
        if ask(&self) { Ok(()) } else { Err(self.problem) }
    }
}

/// Everything that can be seen without Nix. It takes a few milliseconds.
pub fn look(order: &Order, ask: Ask) -> Result<(), Problem> {
    if is_switching() {
        return Err(another_switch());
    }
    let updates = !order.updates.is_empty();
    if updates {
        can_write(&order.place.lock())?;
    }
    let boot = || {
        let running = Path::new(generations::RUNNING);
        // Most updates bring a kernel, and it is about as large as the one before.
        updates.then(|| boot_is_full(size_of(&boot_files(running)), true)).flatten()
    };
    let questions = [files(&order.place), little_room(), boot(), blocked(order)];
    questions.into_iter().flatten().try_for_each(|question| question.put(ask))
}

pub fn another_switch() -> Problem {
    Problem::new("Another switch is running", "Wait until it is done, then try again.")
        .because("Some other program is changing the system right now, and only one can do that at a time.")
}

/// Whether some program changes the system right now. Nobody is disturbed by that question, because it only reads the
/// list of locks.
pub fn is_switching() -> bool {
    let Ok(file) = fs::metadata(SWITCH) else { return false };
    let (device, number) = (file.dev(), file.ino());
    let locks = fs::read_to_string("/proc/locks").unwrap_or_default();
    is_locked(&locks, (libc::major(device), libc::minor(device), number))
}

/// "1: FLOCK  ADVISORY  WRITE 9488 fe:00:6938625 0 EOF"
fn is_locked(locks: &str, (major, minor, number): (u32, u32, u64)) -> bool {
    let name = format!("{major:02x}:{minor:02x}:{number}");
    locks.lines().any(|line| line.contains(" FLOCK ") && line.split_whitespace().any(|word| word == name))
}

/// Whether the new sources could be written down at the end. A new file takes the place of the old one, so the folder
/// counts and not the file.
pub fn can_write(lock: &Path) -> Result<(), Problem> {
    let file = fs::canonicalize(lock).unwrap_or_else(|_| lock.to_path_buf());
    let Some(folder) = file.parent().filter(|folder| folder.is_dir()) else { return Ok(()) };
    let Ok(path) = CString::new(folder.as_os_str().as_bytes()) else { return Ok(()) };
    // SAFETY: The path ends with a zero, and the call only asks.
    if unsafe { libc::access(path.as_ptr(), libc::W_OK | libc::X_OK) } == 0 {
        return Ok(());
    }
    let name = paths::display(folder);
    let is_fixed = std::io::Error::last_os_error().raw_os_error() == Some(libc::EROFS);
    let (reason, advice) = if is_fixed {
        (format!("The disk with {name} is read-only."), "Mount it so that it can be written, then try again.")
    } else {
        (
            format!("The folder {name} does not belong to your user, so the new versions cannot be kept."),
            "Give the folder to your own user, then try again.",
        )
    };
    Err(Problem::new("flake.lock cannot be written", advice).because(reason).after_change())
}

/// Files that the configuration names, but that Nix will not see.
fn files(place: &Place) -> Option<Question> {
    let missing = place.missing_files();
    let first = missing.first()?;
    let (title, it) = match missing.len() {
        1 => (format!("Git does not know {first} yet"), "it"),
        count => (format!("Git does not know {count} files yet"), "them"),
    };
    let names = known::names(&missing);
    let advice =
        format!("Run “git add {}” in the folder, then try again.", missing[..missing.len().min(3)].join(" "));
    let reason = format!(
        "The configuration needs {names}, and Nix only sees what Git knows. Without {it} the build most likely fails."
    );
    Some(Question::new(Doubt::Files, Problem::new(title, advice).because(reason)))
}

/// Programs of the lists that Nix refuses to build with these sources, as far as the list of packages says that already.
fn blocked(order: &Order) -> Option<Question> {
    let inputs = lock::read(&order.place.lock()).ok()?;
    let sources = || inputs.iter().filter(|input| input.origin.is_nixpkgs());
    let input = sources().find(|input| input.name == "nixpkgs").or_else(|| sources().next())?;
    let update = order.updates.get(&input.name);
    let index = Index::recall(input.origin.branch().filter(|branch| index::is_channel(branch))?)?;
    // Another list can only guess.
    if index.revision != *update.unwrap_or(&input.revision) {
        return None;
    }
    let Home::Lists(lists) = Home::find(&order.place) else { return None };
    let programs = refused(&lists, &order.programs, update.is_some(), &index);
    let files = order.place.nix_files().into_iter();
    let mut texts = files.filter_map(|name| fs::read_to_string(order.place.folder.join(name)).ok());
    if programs.is_empty() || texts.any(|text| ALLOWS.iter().any(|word| text.contains(word))) {
        return None;
    }
    let names: Vec<String> = programs.iter().map(|one| one.name.clone()).collect();
    let (title, them) = match names.as_slice() {
        [name] => (format!("Nix does not build {name} right now"), "it"),
        names => (format!("Nix does not build {} of your programs right now", names.len()), "them"),
    };
    let names = known::names(&names);
    let problem = Problem {
        programs: programs.into(),
        ..Problem::new(title, format!("Until that is repaired, everything else can go on without {them}."))
    };
    let reason =
        format!("Nixpkgs marks {names} as broken or as not safe, so the whole system would not build.");
    Some(Question::new(Doubt::Programs, problem.because(reason)))
}

/// The programs that are on after these changes, although this list of packages says that Nix refuses them. With the same
/// sources as before, what is in the system already has shown that it works.
fn refused(lists: &Lists, changes: &[Change], is_update: bool, index: &Arc<Index>) -> Vec<Culprit> {
    let known = lists.programs.iter().filter(|program| is_update || program.state != State::Built);
    let names = known.map(|program| &program.name).chain(changes.iter().map(|change| &change.name));
    let is_plain = |name: &&String| {
        let mut lines = lists.standing(name, changes).into_values();
        lines.any(|line| line.is_on && line.form == Form::default())
    };
    let names: HashSet<String> = names.filter(is_plain).cloned().collect();
    let found = index.pick(&names).into_iter().filter(|(_, found)| found.entry().is_blocked);
    let mut names: Vec<String> = found.map(|(name, _)| name).collect();
    names.sort();
    names.iter().map(|name| Culprit::new(name)).collect()
}

fn little_room() -> Option<Question> {
    let left = |path: &str| storage::room(path).map(|disk| disk.left);
    if let Some(left) = left(store::STORE).filter(|left| *left < LITTLE) {
        return Some(disk_is_full(format!("Only {} are free.", known::size(left))));
    }
    let own = paths::state_dir();
    let own = own.ancestors().find(|folder| folder.is_dir())?;
    let left = left(own.to_str()?).filter(|left| *left < NOTES)?;
    let reason = format!("Only {} are free where your own files are.", known::size(left));
    let problem = Problem::new(
        "The disk with your files is full",
        "Delete something that you do not need, then try again.",
    );
    Some(Question::new(Doubt::Disk, problem.because(reason)))
}

/// Whether everything that comes has enough room.
pub fn room(unpacked: u64) -> Option<Question> {
    let left = storage::disk()?.left;
    (unpacked > left).then(|| {
        let (needed, left) = (known::size(unpacked), known::size(left));
        disk_is_full(format!("The new packages need {needed}, and only {left} are free."))
    })
}

fn disk_is_full(reason: String) -> Question {
    let advice = "Free some space on the page Storage, then try again.";
    Question::new(Doubt::Disk, Problem::new("The disk has too little room", advice).because(reason))
}

/// Whether the boot menu has room for a new kernel. Only a disk of its own can be too small for that.
fn boot_is_full(needed: u64, is_guess: bool) -> Option<Question> {
    let (folder, left) = boot_disk()?;
    (needed > left).then(|| {
        let about = if is_guess { "about " } else { "" };
        let reason = format!(
            "A new kernel needs {about}{}, and {folder} has only {} left.",
            known::size(needed),
            known::size(left)
        );
        let advice = "Delete old generations on the page Generations, then try again.";
        Question::new(
            Doubt::Boot,
            Problem::new(format!("There is no room in {folder}"), advice).because(reason),
        )
    })
}

/// What to say about a system that is built, if its kernel does not fit any more.
pub fn boot_warning(system: &Path) -> Option<String> {
    let mut files = boot_files(system);
    // What another generation has is there already.
    for (_, _, link) in generations::links(Path::new(generations::PROFILES), "system") {
        let old = boot_files(&link);
        files.retain(|file| !old.contains(file));
    }
    let question = boot_is_full(size_of(&files), false)?;
    Some(format!("{} Delete old generations before you switch.", question.problem.reason))
}

/// Kernel and initrd of a system.
fn boot_files(system: &Path) -> Vec<PathBuf> {
    ["kernel", "initrd"].iter().filter_map(|name| fs::canonicalize(system.join(name)).ok()).collect()
}

fn size_of(files: &[PathBuf]) -> u64 {
    files.iter().filter_map(|file| Some(fs::metadata(file).ok()?.len())).sum()
}

/// The disk with the boot menu and how much is left of it, if it is not the one with everything else.
fn boot_disk() -> Option<(&'static str, u64)> {
    let device = |path: &str| fs::metadata(path).ok().map(|data| data.dev());
    let (whole, store) = (device("/")?, device(store::STORE));
    let is_own = |path: &&str| device(path).is_some_and(|own| own != whole && Some(own) != store);
    let folder = ["/efi", "/boot/efi", "/boot"].into_iter().find(is_own)?;
    Some((folder, storage::room(folder)?.left))
}

/// What to do if servers with packages do not answer. `built` are the packages that have to be built because of that. The
/// answer is what to remember about it if that is not worth a question.
pub fn without_servers(
    silent: &BTreeSet<String>,
    built: &[String],
    known: &Known,
    ask: Ask,
) -> Result<Option<String>, Problem> {
    if built.is_empty() || (silent.is_empty() && !known.is_offline) {
        return Ok(None);
    }
    let names: Vec<String> = silent.iter().cloned().collect();
    let title = match (known.is_offline, names.as_slice()) {
        (true, _) | (_, []) => "There is no connection to the internet".to_string(),
        (_, [name]) => format!("{name} does not answer"),
        (_, names) => format!("{} do not answer", known::names(names)),
    };
    let packages = known::names(built);
    if built.len() < MANY {
        return Ok(Some(format!("{title}, so this was built here: {packages}")));
    }
    let reason = format!(
        "Without it, this computer has to build {} packages itself: {packages}. That can take many hours.",
        built.len()
    );
    let problem = Problem::new(title, "Try again later. Nothing gets lost by waiting.").because(reason);
    Question::new(Doubt::Cache, problem).put(ask).map(|()| None)
}

/// Files that are named in a text of Nix with their way from its own folder, such as `./disk.nix` or `../users`. A file
/// that may be missing is not one of them.
pub fn named_files(text: &str, folder: &Path) -> BTreeSet<PathBuf> {
    let is_part = |letter: char| letter.is_alphanumeric() || "._-+/".contains(letter);
    let mut is_comment = false;
    let (mut found, mut optional) = (BTreeSet::new(), BTreeSet::new());
    for line in text.lines() {
        let mut line = line;
        if is_comment {
            let Some((_, rest)) = line.split_once("*/") else { continue };
            (is_comment, line) = (false, rest);
        }
        let mut code = String::new();
        while let Some((before, rest)) = line.split_once("/*") {
            code += before;
            match rest.split_once("*/") {
                Some((_, rest)) => line = rest,
                None => (is_comment, line) = (true, ""),
            }
        }
        code += line;
        let end = code
            .match_indices('#')
            .find(|(at, _)| code[..*at].chars().next_back().is_none_or(char::is_whitespace));
        let code = &code[..end.map_or(code.len(), |(at, _)| at)];
        let mut from = 0;
        while let Some(at) = code[from..].find("./").map(|at| from + at) {
            let start = if code[..at].ends_with('.') { at - 1 } else { at };
            let end = code[at..].find(|letter| !is_part(letter)).map_or(code.len(), |end| at + end);
            from = end;
            // "a/./b" is part of something else, and a name that goes on with "${" is not known.
            if code[..start].chars().next_back().is_some_and(is_part) || code[end..].starts_with("${") {
                continue;
            }
            let Some(path) = resolve(folder, &code[start..end]) else { continue };
            let is_asked = code[..start].trim_end().trim_end_matches('(').trim_end().ends_with("pathExists");
            if is_asked { &mut optional } else { &mut found }.insert(path);
        }
    }
    &found - &optional
}

fn resolve(folder: &Path, path: &str) -> Option<PathBuf> {
    let mut whole = folder.to_path_buf();
    for part in Path::new(path).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                whole.pop().then_some(())?;
            }
            Component::Normal(name) => whole.push(name),
            _ => return None,
        }
    }
    Some(whole)
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, os::unix::fs::PermissionsExt};

    use super::*;
    use crate::{
        engine::lists::{Action, Line, Program, Release},
        util::Scratch,
    };

    #[test]
    fn a_switch_holds_its_file() {
        let locks = "1: FLOCK  ADVISORY  WRITE 9488 00:1a:6938625 0 EOF\n2: POSIX  ADVISORY  READ 9488 fe:00:594041 128 128\n";
        assert!(is_locked(locks, (0, 26, 6_938_625)));
        assert!(!is_locked(locks, (0, 26, 693)) && !is_locked(locks, (254, 0, 594_041)));
    }

    #[test]
    fn names_of_files() {
        let text = "{ # ./comment.nix\n  imports = [ ./a.nix ../users/b.nix ./c ];\n  /* ./old.nix\n ./older.nix */ x = ./d.png;
            url = \"git+ssh://a/./b\"; y = ./${name}.nix; z = ./e/${name};
            local = if builtins.pathExists ./f.nix then import ./f.nix else { };\n}";
        let found: Vec<String> =
            named_files(text, Path::new("/n/hosts")).iter().map(|path| path.display().to_string()).collect();
        assert_eq!(found, ["/n/hosts/a.nix", "/n/hosts/c", "/n/hosts/d.png", "/n/users/b.nix"]);
    }

    #[test]
    fn somebody_decides_about_a_doubt() {
        let question = || disk_is_full("Only 5 MB are free.".into());
        let asked = Cell::new(None);
        let answer = |goes_on: bool| {
            question().put(&|question| {
                asked.set(Some(question.doubt));
                goes_on
            })
        };
        assert_eq!(answer(true), Ok(()));
        assert_eq!(asked.get(), Some(Doubt::Disk));
        assert_eq!(answer(false).unwrap_err().again, Again::Despite(Doubt::Disk));
        assert_eq!(room(0), None);
        assert!(room(u64::MAX).is_some());
    }

    #[test]
    fn programs_that_nix_refuses() {
        let text = "nix-manager packages 1\tabc\nholey\tholey\t1\tb\t\tA\nmpv\tmpv\t2\t-\t\tB\nold\told\t1\tb\t\tC\n";
        let index = Arc::new(Index::parse(text.into()).unwrap());
        let line = |is_on, form| Line { list: "programs.nix".into(), is_on, form, ..Line::default() };
        let program =
            |name: &str, line: Line, state| Program { name: name.into(), line, others: Vec::new(), state };
        let mut lists = Lists::default();
        lists.programs = vec![
            program("holey", line(true, Form::default()), State::Built),
            program("mpv", line(true, Form::default()), State::NotBuilt),
            program("old", line(false, Form::default()), State::Built),
        ];
        let refused = |lists: &Lists, changes: &[Change], is_update| {
            let programs = refused(lists, changes, is_update, &index);
            programs.into_iter().map(|one| one.name).collect::<Vec<_>>()
        };
        let old = |action| [Change { list: "programs.nix".into(), name: "old".into(), action }];
        // What is in the system already works with these sources, and nobody knows that about others.
        assert_eq!(refused(&lists, &[], false), Vec::<String>::new());
        assert_eq!(refused(&lists, &[], true), ["holey"]);
        assert_eq!(refused(&lists, &old(Action::Switch(true)), false), ["old"]);
        assert_eq!(refused(&lists, &old(Action::Switch(true)), true), ["holey", "old"]);
        // The list of packages is only about the main release.
        lists.programs[0].line.form = Form::Package(Some(Release::Stable));
        assert_eq!(refused(&lists, &[], true), Vec::<String>::new());
    }

    #[test]
    fn servers_that_do_not_answer() {
        let known = Known::default();
        let names = |list: &[&str]| -> Vec<String> { list.iter().map(|name| name.to_string()).collect() };
        let silent = BTreeSet::from(["cache.nixos.org".to_string()]);
        let many = names(&["a", "b", "c", "d", "e", "f"]);
        let no: Ask = &|_| false;
        assert_eq!(without_servers(&BTreeSet::new(), &many, &known, no), Ok(None));
        assert_eq!(without_servers(&silent, &[], &known, no), Ok(None));
        let little = without_servers(&silent, &names(&["a"]), &known, no).unwrap().unwrap();
        assert_eq!(little, "cache.nixos.org does not answer, so this was built here: a");
        let problem = without_servers(&silent, &many, &known, no).unwrap_err();
        assert_eq!(
            (problem.again, &problem.title[..]),
            (Again::Despite(Doubt::Cache), "cache.nixos.org does not answer")
        );
        assert_eq!(without_servers(&silent, &many, &known, &|_| true), Ok(None));
        let offline = Known { is_offline: true, ..Known::default() };
        assert!(
            without_servers(&BTreeSet::new(), &many, &offline, no)
                .unwrap_err()
                .title
                .contains("no connection")
        );
    }

    #[test]
    fn a_folder_of_somebody_else() {
        let scratch = Scratch::new("write");
        let folder = scratch.0.join("n");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("flake.lock"), "{}").unwrap();
        // The link is what the program sees, but the file behind it is what it writes.
        let link = scratch.0.join("flake.lock");
        std::os::unix::fs::symlink(folder.join("flake.lock"), &link).unwrap();
        assert_eq!(can_write(&link), Ok(()));
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o500)).unwrap();
        // SAFETY: Only reads a number. Root may write everywhere.
        let is_root = unsafe { libc::geteuid() } == 0;
        assert_eq!(can_write(&link).is_err(), !is_root);
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(can_write(&scratch.0.join("gone/flake.lock")), Ok(()));
    }
}
