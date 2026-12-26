//! Programs that stand in the configuration of the system. The module for NixOS reads them from lists, see
//! `nix/packages.nix`. This tells what is in the lists and what the running system says about it, and works out how the
//! lists look after a change. They are written together with everything else that belongs to an order.

use std::{
    collections::{BTreeMap, btree_map},
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub use super::listfile::{Action, Change};
use super::{
    edit::Rewrite,
    explain::Problem,
    generations, index,
    listfile::{self, Content, Entry},
    place::{self, Place},
    run::{self, git},
};
use crate::paths;

/// What a system says about its lists. It is a part of the system itself.
const KNOWN: &str = "etc/nix-manager/packages.json";
/// The list that is offered to somebody who has none.
const FIRST: &str = "packages.toml";
const FIRST_LINES: &str = "\
# Programs for the whole system. A table is a category, and each line in it a package that is on (true) or off (false).
";
/// Longer than any list that a person made.
const LONGEST: u64 = 1 << 20;
const NO_SWITCH: &str = "is neither true nor false";

/// More news of one kind are only counted.
const NEWS: usize = 3;

/// What to do about a program that the system goes without. The reasons come from `nix/packages.nix`.
pub fn way_on(reason: &str) -> &'static str {
    let says = |words: &[&str]| words.iter().any(|word| reason.contains(word));
    match () {
        () if reason == NO_SWITCH => "Switch it on or off here, and its line is right again.",
        () if says(&["not in Nixpkgs", "another name"]) => "Search for its new name, or remove it.",
        () if says(&["not a package"]) => {
            "It holds other packages. Add the one that you want, and remove this."
        }
        () if says(&["not free"]) => "Allow its licence, or remove it.",
        () if says(&["security holes"]) => "Look for another program. An update can bring it back.",
        () if says(&["kind of computer"]) => "Remove it, or keep it only for a computer that can run it.",
        () => "Switch it off for now. An update can bring it back.",
    }
}

/// Where programs can be written down on this computer.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Home {
    /// The running system has lists.
    Lists(Lists),
    /// The module for NixOS is there, but it has no list yet.
    NoList(Proposal),
    /// Without the module, the only help is a line to copy: `line_to_copy`.
    #[default]
    NoModule,
}

/// All lists of this computer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lists {
    /// As they stand in the configuration. The last one has the last word, and is the best place for something new: if
    /// there are several, it is the one of this computer alone.
    pub files: Vec<List>,
    /// Every program once, sorted by its category and name.
    pub programs: Vec<Program>,
    /// Programs that the running system still has from a list, but that are in none of them any more.
    pub leaving: Vec<String>,
    allows_unfree: bool,
    allowed: BTreeMap<String, bool>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct List {
    /// The place in the configuration, such as `hosts/desk/packages.toml`. A `Change` calls the list the same.
    pub name: String,
    /// Also those with nothing in them.
    pub categories: Vec<String>,
    /// Why it cannot be read. Its programs are missing then.
    pub problem: Option<Problem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub name: String,
    /// The line that counts.
    pub line: Line,
    /// The same program in another list, or once more in the same one.
    pub others: Vec<Line>,
    pub state: State,
}

/// Where a program stands, and what the line says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub list: String,
    /// Empty for a line above all categories.
    pub category: String,
    pub is_on: bool,
}

/// How a program in the lists compares to the running system.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// The system is as the list says.
    Built,
    /// The list has changed, and no system was built from it yet.
    NotBuilt,
    /// The program is on but not in the system, and why: "is not in Nixpkgs".
    LeftOut(String),
}

/// How to start with a first list.
#[derive(Clone, Debug, PartialEq)]
pub struct Proposal {
    pub file: PathBuf,
    /// What somebody has to paste into a file next to it, because the configuration belongs to them.
    pub line: String,
    /// There is such a file already. So the line is missing, or the system was not built since.
    pub is_made: bool,
}

/// The file that the module leaves in the system.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Known {
    lists: Vec<String>,
    packages: BTreeMap<String, Told>,
    allows_unfree: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Told {
    file: String,
    /// Whatever stands in the list, so not always a switch.
    on: serde_json::Value,
    problem: Option<String>,
}

impl Known {
    fn of(system: &str) -> Option<Self> {
        place::recall(&Path::new(system).join(KNOWN))
    }
}

impl Home {
    pub fn find(place: &Place) -> Self {
        Self::from(place, Known::of(generations::RUNNING))
    }

    pub fn lists(&self) -> Option<&Lists> {
        match self {
            Self::Lists(lists) => Some(lists),
            _ => None,
        }
    }

    fn from(place: &Place, known: Option<Known>) -> Self {
        match known {
            None => Self::NoModule,
            Some(known) if known.lists.is_empty() => Self::NoList(Proposal::of(place)),
            Some(known) => Self::Lists(Lists::read(place, &known)),
        }
    }
}

impl Lists {
    fn read(place: &Place, known: &Known) -> Self {
        let mut lists = Self { allows_unfree: known.allows_unfree, ..Self::default() };
        let mut entries: BTreeMap<String, Vec<(&str, Entry)>> = BTreeMap::new();
        for name in &known.lists {
            let text = locate(place, name).and_then(|path| read(name, &path));
            let (content, problem) = match text.and_then(|text| listfile::read(name, &text)) {
                Ok(content) => (content, None),
                Err(problem) => (Content::default(), Some(problem)),
            };
            for entry in content.entries {
                entries.entry(entry.name.clone()).or_default().push((name, entry));
            }
            lists.allowed.extend(content.allowed);
            lists.files.push(List { name: name.clone(), categories: content.categories, problem });
        }
        lists.leaving = lists.leaving(known, |name| entries.contains_key(name));
        let told = |name: &str| known.packages.get(name);
        lists.programs =
            entries.into_iter().filter_map(|(name, all)| Program::from(told(&name), name, all)).collect();
        lists.programs.sort_by_cached_key(|one| (one.line.category.to_lowercase(), one.name.to_lowercase()));
        lists
    }

    fn leaving(&self, known: &Known, is_in_a_list: impl Fn(&str) -> bool) -> Vec<String> {
        // Nobody knows what is in a list that cannot be read.
        let is_read = |file: &str| self.files.iter().all(|list| list.name != file || list.problem.is_none());
        let installed = known.packages.iter().filter(|(_, told)| told.on == true && told.problem.is_none());
        let leaving = installed.filter(|(name, told)| !is_in_a_list(name) && is_read(&told.file));
        leaving.map(|(name, _)| name.clone()).collect()
    }

    /// The program for a package of the index, if it is in a list.
    pub fn find(&self, attribute: &str) -> Option<&Program> {
        let name = listfile::plain_name(attribute)?;
        self.programs.iter().find(|program| program.name == name)
    }

    /// What the next build brings or takes away, because somebody has written that into a list.
    pub fn not_built(&self) -> impl Iterator<Item = &String> {
        let is_new = |program: &&Program| program.state == State::NotBuilt;
        self.programs.iter().filter(is_new).map(|program| &program.name).chain(&self.leaving)
    }

    /// Whether NixOS would install the package, as far as its licence goes. `Action::Allow` with the name of the entry
    /// allows it.
    pub fn allows(&self, entry: &index::Entry) -> bool {
        entry.is_free || self.allows_name(entry.name)
    }

    pub(super) fn allows_name(&self, name: &str) -> bool {
        self.allows_unfree || self.allowed.get(name) == Some(&true)
    }
}

impl Program {
    /// Takes all lines for one program, in the order of the lists. In the last list, the first line counts.
    fn from(told: Option<&Told>, name: String, mut entries: Vec<(&str, Entry)>) -> Option<Self> {
        let last = entries.last()?.0;
        let (list, entry) = entries.remove(entries.iter().position(|(list, _)| *list == last)?);
        let state = entry.is_on.map_or(State::LeftOut(NO_SWITCH.into()), |is_on| State::of(is_on, told));
        let others = entries.into_iter().map(|(list, entry)| Line::of(list, entry)).collect();
        Some(Self { name, line: Line::of(list, entry), others, state })
    }
}

impl Line {
    fn of(list: &str, entry: Entry) -> Self {
        Self { list: list.into(), category: entry.category, is_on: entry.is_on == Some(true) }
    }
}

impl State {
    fn of(is_on: bool, told: Option<&Told>) -> Self {
        let was_on = told.is_some_and(|told| told.on == true);
        match (is_on, was_on, told.and_then(|told| told.problem.as_ref())) {
            (true, true, Some(problem)) => Self::LeftOut(problem.clone()),
            (true, false, _) | (false, true, None) => Self::NotBuilt,
            _ => Self::Built,
        }
    }
}

impl Proposal {
    fn of(place: &Place) -> Self {
        let file = place.folder.join(FIRST);
        let line = format!("programs.nix-manager.packageLists = [ ./{FIRST} ];");
        Self { line, is_made: file.exists(), file }
    }

    /// Makes an empty list and tells Git about it, because Nix does not see it otherwise. That is no commit.
    pub fn make(&self, place: &Place) -> Result<()> {
        let shown = paths::display(&self.file);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&self.file)
            .with_context(|| format!("Cannot make {shown}"))?;
        let made = file
            .write_all(FIRST_LINES.as_bytes())
            .map_err(Into::into)
            .and_then(|()| if place.is_git() { tell_git(place, &self.file) } else { Ok(()) });
        if made.is_err() {
            fs::remove_file(&self.file)?;
        }
        made
    }
}

/// A plain `git add`. A file that is only marked with `-N` would stop every pull that has to put changes aside.
fn tell_git(place: &Place, file: &Path) -> Result<()> {
    let mut command = git(&place.folder, &["add", "--"]);
    command.arg(file);
    run::read(command).map(drop).map_err(|error| {
        let title = format!("Git does not take {}", paths::display(file));
        Problem::new(title, "Look at the state of the folder with “git status”, then try again.")
            .because("Nix would not see it, so it was not made.")
            .showing(error.to_string())
            .into()
    })
}

/// For everybody without the module. The attribute is that of the index, which has quotes where Nix needs them.
pub fn line_to_copy(attribute: &str) -> String {
    format!("environment.systemPackages = [ pkgs.{attribute} ];")
}

/// Finds a list in the configuration. The name comes from the system, and the file can be a link to anywhere.
pub(super) fn locate(place: &Place, name: &str) -> Result<PathBuf, Problem> {
    let path = fs::canonicalize(place.folder.join(name)).map_err(|_| {
        let advice = "The system was built with it. Build it again if the list has another place now.";
        Problem::new(format!("{name} is missing"), advice)
    })?;
    if fs::canonicalize(&place.folder).is_ok_and(|folder| path.starts_with(folder)) {
        return Ok(path);
    }
    let advice = format!("Only files in {} are read and changed.", paths::display(&place.folder));
    Err(Problem::new(format!("{name} is outside of the configuration"), advice))
}

fn read(name: &str, path: &Path) -> Result<String, Problem> {
    let is_list = fs::metadata(path).is_ok_and(|data| data.is_file() && data.len() <= LONGEST);
    let text = if is_list { fs::read_to_string(path) } else { Err(ErrorKind::InvalidData.into()) };
    text.map_err(|error| Problem::new(format!("{name} cannot be read"), error.to_string()))
}

/// Works out the lists with these changes, but does not write them yet.
pub fn plan(place: &Place, changes: &[Change]) -> Result<Vec<Rewrite>> {
    let known = Known::of(generations::RUNNING).unwrap_or_default();
    Ok(rewrite(place, &known.lists, changes)?)
}

/// The text of one list, as it is and as it would be with these changes.
pub fn text(place: &Place, name: &str, changes: &[Change]) -> Result<Rewrite> {
    let path = locate(place, name)?;
    if let Some(file) = plan(place, changes)?.into_iter().find(|file| file.path == path) {
        return Ok(file);
    }
    let text = read(name, &path)?;
    Ok(Rewrite { path, before: text.clone(), after: text })
}

fn rewrite(place: &Place, lists: &[String], changes: &[Change]) -> Result<Vec<Rewrite>, Problem> {
    let mut files: BTreeMap<PathBuf, Rewrite> = BTreeMap::new();
    for change in changes {
        let name = &change.list;
        if !lists.contains(name) {
            let advice = "The running system does not know this list.";
            return Err(Problem::new(format!("Nothing can be written into {name}"), advice));
        }
        // Two names can lead to the same file.
        let path = locate(place, name)?;
        let file = match files.entry(path.clone()) {
            btree_map::Entry::Occupied(file) => file.into_mut(),
            btree_map::Entry::Vacant(file) => {
                let before = read(name, &path)?;
                if fs::metadata(&path).is_ok_and(|data| data.permissions().readonly()) {
                    let advice = "Somebody has protected this file. Nothing was written.";
                    return Err(Problem::new(format!("{name} is read only"), advice));
                }
                file.insert(Rewrite { path, after: before.clone(), before })
            }
        };
        file.after = listfile::change(&file.after, change)?;
    }
    Ok(files.into_values().collect())
}

/// What a new system leaves out although the running one does not, in words.
pub fn left_out(system: &str) -> Vec<String> {
    let [old, new] = [generations::RUNNING, system].map(|path| Known::of(path).unwrap_or_default());
    news(&old, &new)
}

fn news(old: &Known, new: &Known) -> Vec<String> {
    let is_old = |name: &str| old.packages.get(name).is_some_and(|told| told.problem.is_some());
    let mut news: Vec<String> = new
        .packages
        .iter()
        .filter(|(name, _)| !is_old(name))
        .filter_map(|(name, told)| Some(format!("{name} was left out: it {}", told.problem.as_ref()?)))
        .collect();
    let more = news.len().saturating_sub(NEWS);
    if more > 0 {
        news.truncate(NEWS);
        news.push(format!("{more} more programs were left out"));
    }
    news
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    /// A configuration with a list for all computers and one for this computer.
    struct Folder(Place);

    impl Folder {
        fn new(name: &str, shared: &str, own: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("nix-manager-lists-{name}-{}", std::process::id()));
            fs::create_dir_all(folder.join("hosts/desk")).unwrap();
            fs::write(folder.join("packages.toml"), shared).unwrap();
            fs::write(folder.join("hosts/desk/packages.toml"), own).unwrap();
            Self(Place { folder, host: "desk".into() })
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.folder.join(name)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0.folder);
        }
    }

    const SHARED: &str = "packages.toml";
    const OWN: &str = "hosts/desk/packages.toml";

    fn known(packages: &serde_json::Value) -> Known {
        let text = serde_json::json!({
            "version": 1, "lists": [SHARED, OWN], "packages": packages, "allowsUnfree": false,
        });
        serde_json::from_value(text).unwrap()
    }

    fn told(is_on: bool, problem: Option<&str>) -> serde_json::Value {
        serde_json::json!({ "category": "Media", "file": SHARED, "on": is_on, "problem": problem })
    }

    fn change(list: &str, name: &str, action: Action) -> Change {
        Change { list: list.into(), name: name.into(), action }
    }

    #[test]
    fn what_the_lists_and_the_system_say() {
        let shared = "[Media]\nmpv = true\nvlc = true\nsox = true\nodd = 1\n[allow-unfree]\nspotify = true\n";
        let own = "[Players]\nvlc = false\n[Empty]\n[Work]\ngimp = false\nvlc = true\nnew = true\n";
        let folder = Folder::new("say", shared, own);
        let known = known(&serde_json::json!({
            "mpv": told(true, None),
            "vlc": told(true, None),
            "sox": told(true, Some("is marked as broken")),
            "gone": told(true, None),
            "never": told(true, Some("is not in Nixpkgs")),
        }));
        let Home::Lists(lists) = Home::from(&folder.0, Some(known)) else { panic!() };
        assert_eq!(lists.files.iter().map(|list| &list.name[..]).collect::<Vec<_>>(), [SHARED, OWN]);
        assert_eq!(lists.files[1].categories, ["Empty", "Players", "Work"]);
        assert_eq!(lists.leaving, ["gone"]);
        let seen: Vec<_> = lists
            .programs
            .iter()
            .map(|one| {
                (&one.name[..], &one.line.list[..], one.line.is_on, one.others.len(), one.state.clone())
            })
            .collect();
        let left_out = |reason: &str| State::LeftOut(reason.into());
        let wanted = [
            ("mpv", SHARED, true, 0, State::Built),
            ("odd", SHARED, false, 0, left_out(NO_SWITCH)),
            ("sox", SHARED, true, 0, left_out("is marked as broken")),
            ("vlc", OWN, false, 2, State::NotBuilt),
            ("gimp", OWN, false, 0, State::Built),
            ("new", OWN, true, 0, State::NotBuilt),
        ];
        assert_eq!(seen, wanted);
        assert_eq!(lists.find("mpv").map(|one| &one.line.category[..]), Some("Media"));
        let entry = |name| index::Entry {
            attribute: name,
            name,
            version: "",
            is_free: false,
            is_blocked: false,
            page: "",
            description: "",
        };
        assert!(lists.allows(&entry("spotify")) && !lists.allows(&entry("vscode")));
    }

    #[test]
    fn a_list_that_cannot_be_read() {
        let folder = Folder::new("broken", "[Media]\nmpv = tru\n", "[Media]\nsox = true\n");
        let known = known(&serde_json::json!({ "mpv": told(true, None) }));
        let lists = Lists::read(&folder.0, &known);
        assert_eq!(lists.files[0].problem.as_ref().unwrap().title, "packages.toml has a mistake");
        assert_eq!((lists.programs.len(), lists.leaving.len()), (1, 0));

        for (name, text) in [("/etc/passwd", "outside of the configuration"), ("hosts/none.toml", "missing")]
        {
            let error = locate(&folder.0, name).unwrap_err().title;
            assert!(error.ends_with(text), "{error}");
        }
        assert!(read("hosts", &folder.path("hosts")).is_err());
        symlink("/etc/hostname", folder.path("link.toml")).unwrap();
        assert!(locate(&folder.0, "link.toml").is_err());
    }

    #[test]
    fn changes_in_several_lists() {
        let folder = Folder::new("several", "[Media]\nmpv = true\n", "");
        let lists = [SHARED.to_string(), OWN.to_string()];
        let add = |category: &str| Action::Add { category: category.into(), is_on: true };
        let changes = [
            change(SHARED, "mpv", Action::Remove),
            change(OWN, "mpv", add("Players")),
            change(OWN, "sox", add("Players")),
        ];
        let files = rewrite(&folder.0, &lists, &changes).unwrap();
        let texts: Vec<_> = files.iter().map(|file| (&file.before[..], &file.after[..])).collect();
        assert_eq!(
            texts,
            [("", "[Players]\nmpv = true\nsox = true\n"), ("[Media]\nmpv = true\n", "[Media]\n")]
        );
        // Nothing is written before all of it is known to work.
        assert_eq!(fs::read_to_string(folder.path(SHARED)).unwrap(), "[Media]\nmpv = true\n");

        let title = |changes: &[Change]| rewrite(&folder.0, &lists, changes).unwrap_err().title;
        assert_eq!(title(&[change("flake.nix", "mpv", add("a"))]), "Nothing can be written into flake.nix");
        assert_eq!(title(&[change(SHARED, "sox", Action::Remove)]), "sox is not in this list");
        fs::set_permissions(folder.path(SHARED), fs::Permissions::from_mode(0o444)).unwrap();
        assert_eq!(title(&changes), "packages.toml is read only");
    }

    #[test]
    fn a_first_list() {
        let folder = Folder::new("first", "", "");
        let place = &folder.0;
        fs::remove_file(folder.path(SHARED)).unwrap();
        assert_eq!(Home::from(place, None), Home::NoModule);
        let find = || match Home::from(place, Some(Known::default())) {
            Home::NoList(proposal) => proposal,
            other => panic!("{other:?}"),
        };
        run::read(git(&place.folder, &["init", "--quiet"])).unwrap();
        fs::write(folder.path(".gitignore"), "*.toml\n").unwrap();
        assert!(!find().is_made);
        // Nix would not see a file that Git ignores.
        assert_eq!(
            find().make(place).unwrap_err().to_string(),
            format!("Git does not take {}", paths::display(&find().file))
        );
        assert!(!find().is_made);
        fs::remove_file(folder.path(".gitignore")).unwrap();
        find().make(place).unwrap();
        assert!(find().is_made && find().make(place).is_err());
        assert_eq!(run::read(git(&place.folder, &["ls-files"])).unwrap(), "packages.toml\n");
        assert_eq!(place.unknown_files(), ["hosts/desk/packages.toml"]);
        assert_eq!(listfile::read("", FIRST_LINES).unwrap(), Content::default());
    }

    #[test]
    fn news_about_a_new_system() {
        let broken = || told(true, Some("is marked as broken"));
        let old = known(&serde_json::json!({ "a": broken(), "b": told(true, None) }));
        let new = known(&serde_json::json!({ "a": broken(), "b": broken() }));
        assert_eq!(news(&old, &new), ["b was left out: it is marked as broken"]);
        let names = ["a", "b", "c", "d", "e"].map(|name| (name.to_string(), broken()));
        let new = known(&serde_json::Value::Object(names.into_iter().collect()));
        assert_eq!(news(&Known::default(), &new).last().unwrap(), "2 more programs were left out");
    }

    #[test]
    fn there_is_a_way_on_for_every_reason() {
        let known = include_str!("../../nix/packages.nix").lines().map(str::trim);
        let reasons: Vec<&str> = known
            .filter_map(|line| line.strip_prefix('"')?.trim_end_matches(';').strip_suffix('"'))
            .collect();
        let last = way_on("does not work in this version of Nixpkgs");
        let without: Vec<_> = reasons.iter().filter(|reason| way_on(reason) == last).collect();
        assert_eq!(without, [&"is marked as broken", &"does not work in this version of Nixpkgs"]);
        assert!(reasons.contains(&NO_SWITCH) && reasons.len() > 8, "{reasons:?}");
    }
}
