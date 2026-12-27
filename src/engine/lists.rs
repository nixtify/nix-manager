//! Programs that stand in the configuration of the system, each in a line of a list such as `programs.nix`. This finds
//! the lists, compares them with the running system, and works out how they look after a change. They are written
//! together with everything else that belongs to an order. Whatever else the configuration installs is not in here.

use std::{
    collections::{BTreeMap, BTreeSet},
    iter,
    path::Path,
};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{
    edit::Rewrite,
    explain::Problem,
    generations, index,
    listfile::{self, Content, Entry},
    marked::{self, Texts},
    place::{self, Place},
};
pub use super::{
    listfile::{Action, Change, Form, Release},
    marked::Proposal,
};

/// What the module for NixOS writes down about the lists. It is a part of the system itself.
const KNOWN: &str = "etc/nix-manager/programs.json";
/// The list that is offered to somebody who has none.
const FIRST: &str = "programs.nix";

/// Where programs can be written down on this computer.
#[derive(Clone, Debug, PartialEq)]
pub enum Home {
    Lists(Lists),
    /// There is no list yet, or nothing leads to it.
    NoList(Proposal),
}

impl Default for Home {
    fn default() -> Self {
        Self::NoList(Proposal::default())
    }
}

/// All lists of this computer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lists {
    /// As they stand in the configuration. The last one is the best place for something new: if there are several, it is
    /// the one of this computer alone.
    pub files: Vec<List>,
    /// Every program once, sorted by its category and name.
    pub programs: Vec<Program>,
    /// Programs that the running system still has from a list, but that are in none of them any more.
    pub leaving: Vec<String>,
    /// Other releases that a program can come from.
    pub releases: Vec<Release>,
    allows_unfree: bool,
    allowed: BTreeSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct List {
    /// The place in the configuration, such as `hosts/desk/programs.nix`. A `Change` calls the list the same.
    pub name: String,
    /// No other computer reads it.
    pub is_own: bool,
    /// Its programs are for one user only, and can come from packages with settings of their own.
    pub is_of_user: bool,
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
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub list: String,
    /// Empty for a line above all categories.
    pub category: String,
    pub is_on: bool,
    #[serde(default)]
    pub form: Form,
}

/// How a program in the lists compares to the running system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// The system is as the list says.
    Built,
    /// The list has changed, and no system was built from it yet.
    NotBuilt,
    /// The system does not say what its lists were. Only the module for NixOS writes that down.
    Unknown,
}

/// The file that the module leaves in the system.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Known {
    /// The text of each list, by its place in the configuration.
    lists: BTreeMap<String, String>,
    releases: Vec<Release>,
    allows_unfree: bool,
}

impl Known {
    fn of(system: &str) -> Option<Self> {
        place::recall(&Path::new(system).join(KNOWN))
    }

    /// How each program was installed when the system was built. Those that were off are missing.
    fn programs(&self) -> BTreeMap<String, Form> {
        let read = |(name, text): (&String, &String)| listfile::read(name, text).ok();
        let entries = self.lists.iter().filter_map(read).flat_map(|content| content.entries);
        entries.filter(|entry| entry.is_on).map(|entry| (entry.name, entry.form)).collect()
    }
}

impl Home {
    pub fn find(place: &Place) -> Self {
        Self::from(place, Known::of(generations::RUNNING).as_ref())
    }

    pub fn lists(&self) -> Option<&Lists> {
        match self {
            Self::Lists(lists) => Some(lists),
            Self::NoList(_) => None,
        }
    }

    fn from(place: &Place, known: Option<&Known>) -> Self {
        let found = names(place, known);
        if found.iter().any(|(_, is_used)| *is_used) {
            let used = found.into_iter().filter(|(_, is_used)| *is_used).map(|(name, _)| name);
            return Self::Lists(Lists::read(place, &used.collect::<Vec<_>>(), known));
        }
        let made = found.into_iter().next_back().map(|(name, _)| name);
        Self::NoList(Proposal::of(place, made, FIRST, listfile::empty()))
    }
}

/// The lists of this computer, and whether anything leads to each of them.
fn names(place: &Place, known: Option<&Known>) -> Vec<(String, bool)> {
    let was_built = |name: &str| known.is_some_and(|known| marked::of_system(&known.lists, name).is_some());
    marked::find(place, listfile::MARK, was_built)
}

impl Lists {
    fn read(place: &Place, names: &[String], known: Option<&Known>) -> Self {
        let mut lists = Self {
            allows_unfree: known.is_some_and(|known| known.allows_unfree),
            releases: known.map(|known| known.releases.clone()).unwrap_or_default(),
            ..Self::default()
        };
        let mut entries: BTreeMap<String, Vec<Line>> = BTreeMap::new();
        let mut of_users: BTreeSet<&str> = BTreeSet::new();
        for name in names {
            let text = marked::locate(place, name).and_then(|path| marked::read(name, &path));
            let (content, problem) = match text.and_then(|text| listfile::read(name, &text)) {
                Ok(content) => (content, None),
                Err(problem) => (Content::default(), Some(problem)),
            };
            for entry in content.entries {
                entries.entry(entry.name.clone()).or_default().push(Line::of(name, entry));
            }
            lists.allowed.extend(content.allowed);
            of_users.extend(content.is_of_user.then_some(name.as_str()));
            let (is_own, categories) = (marked::is_own(place, name), content.categories);
            let is_of_user = content.is_of_user;
            lists.files.push(List { name: name.clone(), is_own, is_of_user, categories, problem });
        }
        let built = known.map(Known::programs);
        // Nobody knows what is in a list that cannot be read.
        if let Some(built) = built.as_ref().filter(|_| lists.files.iter().all(|list| list.problem.is_none()))
        {
            lists.leaving = built.keys().filter(|name| !entries.contains_key(*name)).cloned().collect();
        }
        let built = |line: &Line| built.as_ref().filter(|_| !of_users.contains(line.list.as_str()));
        lists.programs =
            entries.into_iter().filter_map(|(name, lines)| Program::from(name, lines, built)).collect();
        lists.programs.sort_by_cached_key(|one| (one.line.category.to_lowercase(), one.name.to_lowercase()));
        lists
    }

    /// The program for a package of the index, if it is in a list.
    pub fn find(&self, attribute: &str) -> Option<&Program> {
        let name = listfile::plain_name(attribute)?;
        self.programs.iter().find(|program| program.name == name)
    }

    /// How the lines of a program stand once these changes are made, by the name of the list.
    pub(super) fn standing(&self, program: &str, changes: &[Change]) -> BTreeMap<String, Line> {
        let mut standing: BTreeMap<String, Line> = BTreeMap::new();
        let known = self.programs.iter().find(|known| known.name == program);
        for line in known.into_iter().flat_map(Program::lines) {
            let other = standing.entry(line.list.clone()).or_insert_with(|| line.clone());
            other.is_on |= line.is_on;
        }
        for Change { list, action, .. } in changes.iter().filter(|change| change.name == program) {
            match (action, standing.get_mut(list)) {
                (Action::Add { category, is_on, form }, _) => {
                    let (list, category, form) = (list.clone(), category.clone(), form.clone());
                    standing.insert(list.clone(), Line { list, category, is_on: *is_on, form });
                }
                (Action::Remove, _) => _ = standing.remove(list),
                (Action::Switch(is_on), Some(line)) => line.is_on = *is_on,
                (Action::Move { category }, Some(line)) => line.category.clone_from(category),
                (Action::Turn(form), Some(line)) => line.form = form.clone(),
                _ => {}
            }
        }
        standing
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
        self.allows_unfree || self.allowed.contains(name)
    }
}

impl Program {
    /// All lines for it, the one that counts first.
    pub fn lines(&self) -> impl Iterator<Item = &Line> {
        iter::once(&self.line).chain(&self.others)
    }

    /// Takes all lines for one program. One that is on is enough for the system, and else the first one counts.
    fn from<'a>(
        name: String,
        mut lines: Vec<Line>,
        built: impl Fn(&Line) -> Option<&'a BTreeMap<String, Form>>,
    ) -> Option<Self> {
        let counts = lines.iter().position(|line| line.is_on).unwrap_or(0);
        let line = (!lines.is_empty()).then(|| lines.remove(counts))?;
        let state = match built(&line) {
            None => State::Unknown,
            Some(built) if built.get(&name) == line.is_on.then_some(&line.form) => State::Built,
            Some(_) => State::NotBuilt,
        };
        Some(Self { name, line, others: lines, state })
    }
}

impl Line {
    fn of(list: &str, entry: Entry) -> Self {
        Self { list: list.into(), category: entry.category, is_on: entry.is_on, form: entry.form }
    }
}

/// Works out the lists with these changes, but does not write them yet.
pub fn plan(place: &Place, changes: &[Change]) -> Result<Vec<Rewrite>> {
    let mut texts = Texts::default();
    change(place, changes, &mut texts)?;
    Ok(texts.files())
}

/// The same together with other changes, because a file can be more than a list.
pub fn change(place: &Place, changes: &[Change], texts: &mut Texts) -> Result<(), Problem> {
    if changes.is_empty() {
        return Ok(());
    }
    let known = Known::of(generations::RUNNING);
    let lists: Vec<String> = names(place, known.as_ref()).into_iter().map(|(name, _)| name).collect();
    rewrite(place, &lists, changes, texts)
}

/// The text of one list, as it is and as it would be with these changes.
pub fn text(place: &Place, name: &str, changes: &[Change]) -> Result<Rewrite> {
    let path = marked::locate(place, name)?;
    if let Some(file) = plan(place, changes)?.into_iter().find(|file| file.path == path) {
        return Ok(file);
    }
    let text = marked::read(name, &path)?;
    Ok(Rewrite { path, before: text.clone(), after: text })
}

fn rewrite(place: &Place, lists: &[String], changes: &[Change], texts: &mut Texts) -> Result<(), Problem> {
    for change in changes {
        let name = &change.list;
        if !lists.contains(name) {
            let advice = "It is no list of programs for this computer.";
            return Err(Problem::new(format!("Nothing can be written into {name}"), advice));
        }
        let text = texts.of(place, name)?;
        *text = listfile::change(text, change)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt};

    use super::*;
    use crate::{
        engine::run::{self, git},
        paths,
        util::Scratch,
    };

    const SHARED: &str = "programs.nix";
    const OWN: &str = "hosts/desk/programs.nix";

    /// A list with these lines in it.
    fn list(lines: &str) -> String {
        listfile::empty().replace("pkgs; [\n", &format!("pkgs; [\n{lines}\n"))
    }

    /// A configuration with a list for all computers and one for this computer.
    fn folder(name: &str, shared: &str, own: &str) -> (Scratch, Place) {
        let scratch = Scratch::new(&format!("lists-{name}"));
        let place = Place { folder: scratch.0.clone(), host: "desk".into() };
        fs::create_dir_all(place.folder.join("hosts/desk")).unwrap();
        fs::create_dir_all(place.folder.join("hosts/lap")).unwrap();
        let write = |name: &str, text: &str| fs::write(place.folder.join(name), text).unwrap();
        write("flake.nix", "{ a = ./hosts/desk; b = ./hosts/lap; }");
        write("hosts/desk/default.nix", "{ imports = [ ../../programs.nix ./programs.nix ]; }");
        write("hosts/lap/default.nix", "{ imports = [ ./programs.nix ]; }");
        write("hosts/lap/programs.nix", &list("    tlp"));
        write(SHARED, shared);
        write(OWN, own);
        (scratch, place)
    }

    fn known(lists: &[(&str, &str)]) -> Known {
        let lists =
            lists.iter().map(|(name, text)| (format!("nested/{name}"), (*text).to_string())).collect();
        Known { lists, ..Known::default() }
    }

    fn order(list: &str, name: &str, action: Action) -> Change {
        Change { list: list.into(), name: name.into(), action }
    }

    fn add(category: &str) -> Action {
        Action::Add { category: category.into(), is_on: true, form: Form::default() }
    }

    #[test]
    fn what_the_lists_and_the_system_say() {
        let shared = list("    # Media\n    mpv\n    vlc\n    # off: sox");
        let own =
            list("    # Players\n    # off: vlc\n    stable.gimp\n\n    # Empty\n\n    # Work\n    new");
        let (_folder, place) = folder("say", &shared, &own);
        let before = [&list("    mpv\n    vlc\n    sox\n    gone"), &list("    gimp")];
        let known = known(&[(SHARED, before[0]), (OWN, before[1])]);
        let Home::Lists(lists) = Home::from(&place, Some(&known)) else { panic!() };
        assert_eq!(lists.files.iter().map(|list| &list.name[..]).collect::<Vec<_>>(), [SHARED, OWN]);
        assert_eq!(lists.files[1].categories, ["Players", "Empty", "Work"]);
        assert_eq!(lists.leaving, ["gone"]);
        let seen = |lists: &Lists| {
            let one = |one: &Program| {
                (one.name.clone(), one.line.list.clone(), one.line.is_on, one.others.len(), one.state)
            };
            lists.programs.iter().map(one).collect::<Vec<_>>()
        };
        let wanted = [
            ("mpv", SHARED, true, 0, State::Built),
            ("sox", SHARED, false, 0, State::NotBuilt),
            ("vlc", SHARED, true, 1, State::Built),
            ("gimp", OWN, true, 0, State::NotBuilt),
            ("new", OWN, true, 0, State::NotBuilt),
        ];
        let wanted = wanted.map(|(name, list, is_on, others, state)| {
            (name.to_string(), list.to_string(), is_on, others, state)
        });
        assert_eq!(seen(&lists), wanted);
        // Without the module, nobody knows what the system was built from.
        let Home::Lists(lists) = Home::from(&place, None) else { panic!() };
        assert!(lists.leaving.is_empty() && lists.programs.iter().all(|one| one.state == State::Unknown));
    }

    #[test]
    fn a_list_that_cannot_be_read() {
        let (_folder, place) = folder("broken", &list("    mpv = ;"), &list("    sox"));
        let known = known(&[(SHARED, &list("    mpv"))]);
        let Home::Lists(lists) = Home::from(&place, Some(&known)) else { panic!() };
        assert_eq!(lists.files[0].problem.as_ref().unwrap().title, "programs.nix has a mistake");
        assert_eq!((lists.programs.len(), lists.leaving.len()), (1, 0));
    }

    #[test]
    fn changes_in_several_lists() {
        let (_folder, place) = folder("several", &list("    mpv"), &listfile::empty());
        let lists = [SHARED.to_string(), OWN.to_string()];
        let changes = [
            order(SHARED, "mpv", Action::Remove),
            order(OWN, "mpv", add("Players")),
            order(OWN, "sox", add("Players")),
        ];
        let files = plan(&place, &changes).unwrap();
        let texts: Vec<_> = files.iter().map(|file| (&file.before[..], &file.after[..])).collect();
        let (own, shared) = (list("    # Players\n    mpv\n    sox"), list("    mpv"));
        assert_eq!(texts, [(&listfile::empty()[..], &own[..]), (&shared, &listfile::empty())]);
        // Nothing is written before all of it is known to work.
        assert_eq!(fs::read_to_string(place.folder.join(SHARED)).unwrap(), shared);

        let title =
            |changes: &[Change]| rewrite(&place, &lists, changes, &mut Texts::default()).unwrap_err().title;
        assert_eq!(title(&[order("flake.nix", "mpv", add("a"))]), "Nothing can be written into flake.nix");
        let other = order("hosts/lap/programs.nix", "mpv", add("a"));
        assert!(
            plan(&place, &[other])
                .unwrap_err()
                .to_string()
                .starts_with("Nothing can be written into hosts/lap")
        );
        assert_eq!(title(&[order(SHARED, "sox", Action::Remove)]), "sox is not in this list");
        fs::set_permissions(place.folder.join(SHARED), fs::Permissions::from_mode(0o444)).unwrap();
        assert_eq!(title(&changes), "programs.nix is read only");
    }

    #[test]
    fn a_first_list() {
        let (_folder, place) = folder("first", "", "");
        for name in [SHARED, OWN] {
            fs::remove_file(place.folder.join(name)).unwrap();
        }
        fs::write(place.folder.join("hosts/desk/default.nix"), "{ }").unwrap();
        let find = || match Home::from(&place, None) {
            Home::NoList(proposal) => proposal,
            other => panic!("{other:?}"),
        };
        run::read(git(&place.folder, &["init", "--quiet"])).unwrap();
        fs::write(place.folder.join(".gitignore"), "programs.nix\n").unwrap();
        assert_eq!((&find().name[..], &find().line[..]), (OWN, "imports = [ ./programs.nix ];"));
        assert!(!find().is_made);
        // Nix would not see a file that Git ignores.
        let error = find().make(&place).unwrap_err().to_string();
        assert_eq!(error, format!("Git does not take {}", paths::display(&find().file)));
        assert!(!find().is_made);
        fs::remove_file(place.folder.join(".gitignore")).unwrap();
        find().make(&place).unwrap();
        assert!(find().is_made && find().make(&place).is_err());
        assert_eq!(run::read(git(&place.folder, &["ls-files"])).unwrap(), format!("{OWN}\n"));
        // It counts as soon as something leads to it.
        fs::write(place.folder.join("hosts/desk/default.nix"), "{ imports = [ ./programs.nix ]; }").unwrap();
        assert_eq!(Home::from(&place, None).lists().unwrap().files[0].name, OWN);
        // Without a folder for each computer, there is one list for all.
        fs::remove_dir_all(place.folder.join("hosts")).unwrap();
        assert_eq!((&find().name[..], find().is_made), (SHARED, false));
    }
}
