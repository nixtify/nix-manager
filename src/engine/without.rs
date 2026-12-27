//! One program of the lists can stop everything else, because it does not build any more or Nixpkgs has thrown it out.
//! This finds out after a failure which ones that are, and makes the same job without them.
//!
//! Names do not lead from a recipe to a line of a list: `mpv` is made by `mpv-with-scripts`, and the same package can come
//! from two releases. So Nix is asked once how it makes each program, which takes a few seconds. What had to be built is
//! known from before, and the store says at once what each of these recipes needs. That is the way from what failed up to
//! the programs, and it shows whether anything else needs it too.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
};

use anyhow::{Context, Error, Result};
use serde::{Deserialize, Serialize};

use super::{
    draft::{Wanted, Wish},
    explain::{Again, Clues, Problem, cause},
    history::Task,
    known::{self, Known},
    listfile,
    lists::{self, Action, Change, Form, Home, Line, Lists, Program},
    live::Live,
    marked,
    nixlog::{self, Reader},
    place::Place,
    prepare::Worked,
    rules::{flat, value},
    store::{self, Needs},
};
use crate::{
    paths, util,
    util::{Cancel, Fingerprint},
};

/// Which recipes make each program. The first of `places` has all packages of the system, and the others those of each
/// user. A recipe is empty if Nix refuses it or does not know the package, and `null` if something has none. `works` is
/// false if Nix cannot even read what all programs have in common.
const QUESTION: &str = r#"
{ lines, withPlaces }:
{ config, options, pkgs, ... }:
let
  inherit (builtins) attrValues concatMap elem foldl' head length seq tryEval;
  try = other: value: let answer = tryEval value; in if answer.success then answer.value else other;
  recipe = package: try "" (package.drvPath or null);
  tell = packages: {
    name = if packages == [ ] then null else try null ((head packages).name or null);
    recipes = map recipe packages;
  };
  package = foldl' (set: name: set.${name} or (throw "missing")) pkgs;
  # The list itself stops at the first package that is not there, and what each file wants to add does not.
  added = options.environment.systemPackages.definitionsWithLocations;
  # Everything that the file with the module of this name puts into the system.
  module = name:
    let files = map toString ((options.programs.${name}.enable or { }).declarations or [ ]); in
    concatMap (one: if elem (toString one.file) files then one.value else [ ]) added;
  ofUser = packages: let recipes = map recipe packages; in try [ "" ] (seq (length recipes) recipes);
in
{
  works = try null (seq config pkgs.stdenv.drvPath) != null;
  told = map (line: tell (if line ? module then module line.module else [ (package line.path) ])) lines;
  places = if !withPlaces then [ ] else
    [ (map recipe (concatMap (one: one.value) added)) ]
    ++ map (user: ofUser user.packages) (attrValues config.users.users)
    ++ map (user: ofUser user.home.packages) (attrValues (config.home-manager.users or { }));
}"#;

/// How many programs are tried one by one, to see whether they lead to the same error.
const TRIES: usize = 3;
/// With fewer packages than this, nobody can say from its parts whether something is a collection of all of them.
const FEW: usize = 4;

/// A program of the lists that a job stops at.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Culprit {
    /// As it stands in the list, such as `kdePackages.kate`.
    pub name: String,
    /// NixOS does not know its module any more. Its line has to go, because it does not work with `false` either.
    pub is_gone: bool,
}

impl Culprit {
    pub fn new(name: &str) -> Self {
        Self { name: name.into(), is_gone: false }
    }
}

/// The same job without the programs that it stopped at.
#[derive(Clone, Debug, PartialEq)]
pub struct Detour {
    pub task: Task,
    /// Each program that it leaves out, and how.
    pub programs: Vec<(String, Way)>,
}

/// How a program is left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// Its line stays in the list.
    Off,
    /// Its line goes.
    Gone,
    /// It was only about to come with this job.
    Never,
}

impl Detour {
    /// Finds it for a job that did not work. There is none if these programs are off by now.
    pub fn of(problem: &Problem, task: &Task, lists: &Lists) -> Option<Self> {
        let mut task = task.clone();
        let Task::Prepare { programs: changes, .. } = &mut task else { return None };
        let leave = |one: &Culprit| Some((one.name.clone(), leave_out(one, changes, lists)?));
        let programs: Vec<_> = problem.programs.iter().filter_map(leave).collect();
        (!programs.is_empty()).then_some(Self { task, programs })
    }

    /// Lets what somebody has chosen say the same as the job, so that the next one does not bring these programs back.
    pub fn choose(&self, wanted: &mut Wanted, lists: &Lists) {
        for (name, way) in &self.programs {
            let known = lists.find(name).map(|program| program.line.clone());
            let line = wanted.programs.get(name).and_then(|wish| wish.line.clone()).or(known);
            let line = line.map(|line| Line { is_on: false, ..line });
            match (way, line) {
                (Way::Never, _) | (_, None) => drop(wanted.programs.remove(name)),
                (Way::Gone, _) => {
                    drop(wanted.programs.insert(name.clone(), Wish { line: None, allow: None }))
                }
                (Way::Off, line) => drop(wanted.programs.insert(name.clone(), Wish { line, allow: None })),
            }
        }
    }

    fn is_switch(&self) -> bool {
        self.programs.iter().all(|(_, way)| *way == Way::Off)
    }

    /// What it does, for a button.
    pub fn text(&self) -> String {
        let names = match self.programs.as_slice() {
            [(name, _)] => name.clone(),
            many => format!("{} programs", many.len()),
        };
        if self.is_switch() {
            format!("Switch off {names} and go on")
        } else {
            format!("Go on without {names}")
        }
    }

    /// What happens to the lines in the lists.
    pub fn hint(&self) -> &'static str {
        match self.programs.as_slice() {
            [(_, Way::Off)] => "Its line stays in the list, and you can switch it on again at any time",
            [(_, Way::Gone)] => "NixOS does not know its line any more, so it goes",
            [(_, Way::Never)] => "It does not come into the list. Everything else stays as you chose it",
            _ if self.is_switch() => {
                "Their lines stay in the list, and you can switch them on again at any time"
            }
            _ => "What NixOS does not know any more goes, and what is new does not come",
        }
    }
}

/// Changes a job so that it does without a program. What the job has not changed itself stands in the lists, and that
/// includes what a system that still waits has changed.
fn leave_out(program: &Culprit, changes: &mut Vec<Change>, lists: &Lists) -> Option<Way> {
    let name = &program.name;
    let (before, count) = (lists.standing(name, &[]), changes.len());
    let was_on = |list: &String| before.get(list).is_some_and(|line| line.is_on);
    let only_brings = |change: &Change| {
        let is_on = change.action == Action::Switch(true) && !was_on(&change.list);
        change.name == *name && (before.is_empty() || is_on)
    };
    let mut is_left = false;
    changes.retain(|change| {
        // The licence is allowed right after the program that needs it.
        is_left = if change.action == Action::Allow { is_left } else { only_brings(change) };
        !is_left
    });
    let is_less = changes.len() < count;
    if before.is_empty() {
        return is_less.then_some(Way::Never);
    }
    let (action, way) =
        if program.is_gone { (Action::Remove, Way::Gone) } else { (Action::Switch(false), Way::Off) };
    let lines = lists.standing(name, changes).into_values().filter(|line| line.is_on || program.is_gone);
    let more: Vec<Change> =
        lines.map(|line| Change { list: line.list, name: name.clone(), action: action.clone() }).collect();
    let is_more = !more.is_empty();
    changes.extend(more);
    (is_less || is_more).then_some(way)
}

/// The state of the configuration that a job stopped at.
pub(super) struct Scene<'a> {
    pub place: &'a Place,
    pub lock: &'a str,
    pub live: &'a Live,
    pub cancel: &'a Cancel,
}

/// A line of a list that is on.
struct Asked<'a> {
    program: &'a Program,
    line: &'a Line,
    is_of_user: bool,
}

/// What Nix says about one line.
#[derive(Default, Deserialize)]
struct Told {
    name: Option<String>,
    recipes: Vec<Option<String>>,
}

#[derive(Default, Deserialize)]
struct Answer {
    works: bool,
    told: Vec<Told>,
    places: Vec<Vec<Option<String>>>,
}

impl Told {
    fn is_refused(&self) -> bool {
        refused(&self.recipes) > 0
    }
}

fn refused(recipes: &[Option<String>]) -> usize {
    recipes.iter().flatten().filter(|recipe| recipe.is_empty()).count()
}

/// What came out of the search.
#[derive(Debug, PartialEq)]
struct Found {
    programs: Vec<Culprit>,
    /// Whether everything else works without them, as far as anybody can say.
    helps: bool,
    /// What there is to say about it, in whole sentences.
    text: String,
}

/// Adds to an error which programs of the lists it comes from. `worked` is there if everything could be read, and only a
/// build did not work.
pub(super) fn find(error: Error, clues: &Clues, worked: Option<&Worked>, scene: &Scene) -> Error {
    let problem = match error.downcast::<Problem>() {
        Ok(problem) => problem,
        Err(error) => return error,
    };
    let found = match worked {
        Some(worked) => scene.after_building(clues, worked),
        None => scene.after_reading(clues, &problem),
    };
    match found {
        Some(found) => found.tell(problem, clues).into(),
        None => problem.into(),
    }
}

impl Found {
    fn tell(self, mut problem: Problem, clues: &Clues) -> Problem {
        let reason = problem.reason.strip_suffix(&*clues.waiting).unwrap_or(&problem.reason);
        problem.reason = format!("{reason} {}", self.text).trim().to_string();
        if self.helps {
            let names = all_names(&self.programs);
            problem.advice = format!("{} Everything else can go on without {names}.", problem.advice).into();
            problem.programs = self.programs.into();
        }
        problem
    }
}

fn names(programs: &[Culprit]) -> String {
    known::names(&programs.iter().map(|one| one.name.clone()).collect::<Vec<_>>())
}

/// Nobody has to guess what a button switches off.
fn all_names(programs: &[Culprit]) -> String {
    let names: Vec<&str> = programs.iter().map(|one| one.name.as_str()).collect();
    match names.as_slice() {
        [first @ .., last] if !first.is_empty() => format!("{} and {last}", first.join(", ")),
        _ => names.concat(),
    }
}

impl<'a> Asked<'a> {
    fn all(lists: &'a Lists) -> Vec<Self> {
        let is_of_user =
            |line: &Line| lists.files.iter().any(|list| list.is_of_user && list.name == line.list);
        let lines = |program: &'a Program| program.lines().map(move |line| (program, line));
        let lines = lists.programs.iter().flat_map(lines).filter(|(_, line)| line.is_on);
        lines.map(|(program, line)| Self { program, line, is_of_user: is_of_user(line) }).collect()
    }

    fn culprit(&self) -> Culprit {
        Culprit::new(&self.program.name)
    }

    /// The parts of its name in the packages of the system.
    fn path(&self) -> Vec<&str> {
        let release = self.line.form.release().map(lists::Release::name);
        release.into_iter().chain(self.program.name.split('.')).collect()
    }

    fn in_nix(&self) -> String {
        if self.line.form == Form::Module {
            return format!("{{ module = \"{}\"; }}", self.program.name);
        }
        let parts: Vec<String> = self.path().iter().map(|part| format!("\"{part}\"")).collect();
        format!("{{ path = [ {} ]; }}", parts.join(" "))
    }

    /// Whether the first line of an error is about this program, by its name in the list or by that of its package.
    fn is_named(&self, told: &Told, error: &str) -> bool {
        let last = self.program.name.rsplit('.').next();
        let names = [Some(&*self.program.name), last, told.name.as_deref()];
        let is_part = |letter: char| letter.is_alphanumeric() || "-_.+".contains(letter);
        let mut words = error.split(|letter| !is_part(letter));
        words.any(|word| names.contains(&Some(word)))
    }
}

impl Scene<'_> {
    fn ask(&self, lines: &[Asked], with_places: bool) -> Result<Answer> {
        let lines: Vec<String> = lines.iter().map(Asked::in_nix).collect();
        let question =
            format!("({QUESTION}) {{ lines = [ {} ]; withPlaces = {with_places}; }}", lines.join(" "));
        let answer = self.eval("--json", &question)?;
        serde_json::from_str(&answer).context("Nix did not say how to build the programs")
    }

    /// Asks about the computer, with the sources of the job.
    fn eval(&self, form: &str, question: &str) -> Result<String> {
        let name = Fingerprint::default().with(self.lock).with(question);
        let file = paths::cache_dir().join(format!("asked-{name}.json"));
        util::write_atomic(&file, self.lock.as_bytes(), 0o600)?;
        let mut command = self.place.nix(&["eval", form, "--no-write-lock-file", "--reference-lock-file"]);
        command.arg(&file).args(["--apply", question]);
        command.arg(format!(".#nixosConfigurations.\"{}\"", self.place.host));
        let mut reader = Reader::new(&Live::default()).without_tiles();
        let answer = nixlog::follow(command, self.cancel, &mut reader);
        let _ = fs::remove_file(&file);
        answer
    }

    fn after_building(&self, clues: &Clues, worked: &Worked) -> Option<Found> {
        if clues.recipes.is_empty() {
            return None;
        }
        let needs = store::needs(&worked.builds).ok()?;
        // Most of what a system is made of has nothing to do with programs.
        let is_choice = |path: &&String| store::is_choice(store::split_name(path).0);
        let mut choices = needs.keys().filter(is_choice);
        choices.find(|path| way(&needs, path, &clues.recipes, |_, _| false).is_some())?;
        let Home::Lists(lists) = Home::find(self.place) else { return None };
        let lines = Asked::all(&lists);
        if lines.is_empty() {
            return None;
        }
        self.live.now("Looking for the programs that need it");
        let answer = self.ask(&lines, true).ok()?;
        needed(&worked.recipe, &clues.recipes, &needs, &lines, &answer)
    }

    fn after_reading(&self, clues: &Clues, problem: &Problem) -> Option<Found> {
        let (trace, error) = cause(&clues.message);
        // Whatever has to do with the network is no question of programs.
        if error.is_empty()
            || problem.again != Again::AfterChange && !trace.contains("while evaluating the option")
        {
            return None;
        }
        let Home::Lists(lists) = Home::find(self.place) else { return None };
        if let Some(found) = gone(error, &lists, self.place) {
            return Some(found);
        }
        let lines = Asked::all(&lists);
        let at = Spot::of(trace, error, &lists, self.place);
        if lines.is_empty()
            || at.is_elsewhere && at.program.is_none() && !trace.contains("environment.systemPackages")
        {
            return None;
        }
        self.live.now("Looking for the programs that bring it");
        // Without an answer, the place in the list still says it. A name that is not there at all stops this question as
        // well, but only where all packages of the system are read.
        let answer = self.ask(&lines, at.program.is_none()).unwrap_or_default();
        let is_same = |one: &Asked| {
            let set = if one.line.form == Form::Module { "config.programs" } else { "pkgs" };
            let path = one.path().iter().map(|part| format!(".\"{part}\"")).collect::<String>();
            let end = if one.line.form == Form::Module { ".package.drvPath" } else { ".drvPath" };
            let error = self.eval("--raw", &format!("system: system.{set}{path}{end}")).err();
            error.is_some_and(|error| Problem::of(&error).title == problem.title)
        };
        stopped(error, &at, &lines, &answer, is_same)
    }
}

/// Where Nix was in the configuration when it stopped.
#[derive(Debug, Default, PartialEq)]
struct Spot {
    /// The program in the line that it names.
    program: Option<String>,
    is_in_list: bool,
    /// In another file of the configuration.
    is_elsewhere: bool,
}

impl Spot {
    fn of(trace: &str, error: &str, lists: &Lists, place: &Place) -> Self {
        let known = Known { folder: place.folder.clone(), ..Known::default() };
        let error = flat(error);
        let at = value("\nat {place}:\n", &format!("{error}\n"));
        let definitions = "while evaluating definitions from `";
        let from = trace.rfind(definitions).and_then(|at| trace[at + definitions.len()..].split('\'').next());
        let mut spot = Self::default();
        if let Some([column, line, path]) =
            at.as_deref().map(|at| at.rsplitn(3, ':').collect::<Vec<_>>()).as_deref()
        {
            if let Some(list) = list_at(path, lists, place) {
                spot.is_in_list = true;
                let text = marked::locate(place, list).and_then(|path| marked::read(list, &path)).ok();
                let (line, column) = (line.parse().unwrap_or(0), column.parse().unwrap_or(0));
                spot.program = text.and_then(|text| listfile::program_at(list, &text, line, column));
                return spot;
            }
            spot.is_elsewhere = known.is_own(path);
        }
        if let Some(from) = from.filter(|_| !spot.is_elsewhere) {
            spot.is_in_list = list_at(from, lists, place).is_some();
            spot.is_elsewhere = !spot.is_in_list && known.is_own(from);
        }
        spot
    }
}

/// The list at a path as Nix names it: in its copy of the configuration, or in the folder itself.
fn list_at<'a>(path: &str, lists: &'a Lists, place: &Place) -> Option<&'a str> {
    let folder = fs::canonicalize(&place.folder).unwrap_or_else(|_| place.folder.clone());
    let is_it = |name: &str| {
        let own = folder.join(name);
        match known::inside_source(path) {
            // The configuration can be a folder in something larger, and Nix copies all of it.
            Some(inside) => folder.ancestors().any(|root| root.join(inside) == own),
            None => own == *path || place.folder.join(name) == *path,
        }
    };
    lists.files.iter().map(|list| list.name.as_str()).find(|name| is_it(name))
}

/// Modules in the lists that NixOS does not have any more. The message says it all.
fn gone(error: &str, lists: &Lists, place: &Place) -> Option<Found> {
    let error = flat(error);
    // Each option with the file that sets it, and `None` for whatever else is wrong.
    let set: Vec<Option<(String, String)>> = match value("The option `{option}' does not exist", &error) {
        Some(option) => {
            let files = error.lines().filter_map(|line| value("- In `{file}'", line));
            files.map(|file| Some((option.clone(), file))).collect()
        }
        None => {
            let points = error.strip_prefix("Failed assertions:\n")?.lines();
            let points = points.filter(|line| line.starts_with("- "));
            let read = |line: &str| {
                let rest = line.strip_prefix("- The option definition `")?;
                let (option, rest) = rest.split_once("' in `")?;
                let (file, _) = rest.split_once("' no longer has any effect")?;
                Some((option.to_string(), file.to_string()))
            };
            points.map(read).collect()
        }
    };
    let module = |(option, file): &(String, String)| {
        let name = option.strip_prefix("programs.")?.trim_end_matches(".enable");
        let list = list_at(file, lists, place)?;
        let is_it = |line: &Line| line.list == list && line.form == Form::Module;
        let program = lists.programs.iter().find(|program| program.name == name)?;
        program.lines().any(is_it).then(|| Culprit { name: name.into(), is_gone: true })
    };
    let found: Vec<Option<Culprit>> = set.iter().map(|one| one.as_ref().and_then(module)).collect();
    let helps = found.iter().all(Option::is_some);
    let mut programs: Vec<Culprit> = found.into_iter().flatten().collect();
    programs.dedup();
    let text = match programs.as_slice() {
        [] => return None,
        [_] => String::new(),
        [_, rest @ ..] => format!("So is what switches on {}.", names(rest)),
    };
    Some(Found { programs, helps, text })
}

/// Which programs keep Nix from reading the configuration. It names only the first thing that it finds, but every
/// program that does not work on its own has to go. `is_same` tries whether one of them leads to the same error.
fn stopped(
    error: &str,
    at: &Spot,
    lines: &[Asked],
    answer: &Answer,
    is_same: impl Fn(&Asked) -> bool,
) -> Option<Found> {
    let title = error.lines().next().unwrap_or_default();
    let is_bad = |(_, told): &(&Asked, &Told)| answer.works && told.is_refused();
    let bad: Vec<(&Asked, &Told)> = lines.iter().zip(&answer.told).filter(is_bad).collect();
    let mut programs: Vec<Culprit> = at.program.iter().map(|name| Culprit::new(name)).collect();
    let mut add = |one: &Asked| {
        if !programs.contains(&one.culprit()) {
            programs.push(one.culprit());
        }
    };
    bad.iter().filter(|(one, told)| one.is_named(told, title)).for_each(|(one, _)| add(one));
    let is_known = !programs.is_empty();
    let first = |programs: &[Culprit]| programs.first().map(|one| one.name.clone()).unwrap_or_default();
    let mut text = String::new();
    if !is_known && !at.is_in_list {
        let (same, _) = bad.iter().take(TRIES).find(|(one, _)| is_same(one))?;
        programs.push(same.culprit());
        text = format!("{} needs it.", first(&programs));
    }
    // What is in the lists stands among the packages of the system as well, or among those of a user.
    let in_lists = |is_of_user: bool| -> usize {
        let those = lines.iter().zip(&answer.told).filter(|(one, _)| one.is_of_user == is_of_user);
        those.map(|(_, told)| refused(&told.recipes)).sum()
    };
    let mut places = answer.places.iter().enumerate();
    if at.is_elsewhere || places.any(|(at, place)| refused(place) > in_lists(at > 0)) {
        let name = first(&programs);
        let text = format!(
            "{name} is in your list, but something else in your configuration does not work either, so it does not \
             help to switch it off."
        );
        return Some(Found { programs, helps: false, text });
    }
    let count = programs.len();
    // Packages of one user can have settings of their own, so nobody knows whether these work there.
    for (one, _) in bad.iter().filter(|(one, _)| !one.is_of_user) {
        if !programs.contains(&one.culprit()) {
            programs.push(one.culprit());
        }
    }
    match (count, &programs[count..]) {
        (_, []) => {}
        (0, all) => text = format!("It comes from {}.", names(all)),
        (_, [one]) => text = format!("{text} {} does not work with these sources either.", one.name),
        (_, all) => text = format!("{text} {} do not work with these sources either.", names(all)),
    }
    (!programs.is_empty()).then(|| Found { programs, helps: true, text: text.trim_start().into() })
}

/// The shortest way from a recipe down to one of the others, with both of its ends.
fn way<'a>(
    needs: &'a Needs,
    from: &'a str,
    to: &[String],
    is_cut: impl Fn(&str, &str) -> bool,
) -> Option<Vec<&'a str>> {
    let (mut above, mut open) = (HashMap::from([(from, None)]), VecDeque::from([from]));
    while let Some(path) = open.pop_front() {
        if to.iter().any(|end| end == path) {
            let mut way: Vec<&str> =
                std::iter::successors(Some(path), |path| above.get(path).copied()?).collect();
            way.reverse();
            return Some(way);
        }
        for other in needs.get(path).into_iter().flatten() {
            if !above.contains_key(other.as_str()) && !is_cut(path, other) {
                above.insert(other, Some(path));
                open.push_back(other);
            }
        }
    }
    None
}

/// Which programs need one of the recipes that did not work, and whether the system does without it when they are off.
/// `needs` has only what had to be built. What comes from a server needs nothing of this.
fn needed(system: &str, stuck: &[String], needs: &Needs, lines: &[Asked], answer: &Answer) -> Option<Found> {
    let recipes = |told: &'_ Told| told.recipes.iter().flatten().cloned().collect::<Vec<String>>();
    let made: Vec<(&Asked, Vec<String>)> =
        lines.iter().zip(&answer.told).map(|(one, told)| (one, recipes(told))).collect();
    let needing = |(one, recipes): &(&Asked, Vec<String>)| {
        let way = recipes
            .iter()
            .find_map(|recipe| way(needs, needs.get_key_value(recipe)?.0, stuck, |_, _| false))?;
        Some((one.culprit(), way))
    };
    let found: Vec<(Culprit, Vec<&str>)> = made.iter().filter_map(needing).collect();
    let mut programs: Vec<Culprit> = Vec::new();
    for (one, _) in &found {
        if !programs.contains(one) {
            programs.push(one.clone());
        }
    }
    let (first, down) = found.first()?;
    // What stands more often among the packages of the system than in the lists, something else has put there as well.
    let count =
        |paths: &mut dyn Iterator<Item = &String>, path: &str| paths.filter(|one| *one == path).count();
    let is_only_here = |path: &str| {
        let own = count(&mut made.iter().flat_map(|(_, recipes)| recipes), path);
        answer.places.iter().all(|place| count(&mut place.iter().flatten(), path) <= own)
    };
    let of = |is_module: bool| -> HashSet<&str> {
        let is_it = |(one, _): &&(&Asked, Vec<String>)| {
            (one.line.form == Form::Module) == is_module && programs.contains(&one.culprit())
        };
        let recipes = made.iter().filter(is_it).flat_map(|(_, recipes)| recipes).map(String::as_str);
        recipes.filter(|path| is_only_here(path)).collect()
    };
    let (packages, modules) = (of(false), of(true));
    // What gathers all packages, or is made for each of them, goes on without one. A module takes everything with it that
    // it has set up around its packages.
    let is_cut = |above: &str, path: &str| {
        modules.contains(path) || packages.contains(path) && gathers(above, needs, &answer.places)
    };
    let helps = way(needs, system, stuck, is_cut).is_none();
    let is_itself = down.len() == 1 || is_same_package(down[0], down[down.len() - 1]);
    let it = if stuck.len() > 1 { "them" } else { "it" };
    let mut text = match programs.as_slice() {
        [_] if is_itself && helps => String::new(),
        [_] if is_itself => format!("{} is in your list", first.name),
        [_] => {
            let through = through(first, down).map(|name| format!(", through {name}")).unwrap_or_default();
            format!("{} needs {it}{through}", first.name)
        }
        many => format!("{} need {it}", names(many)),
    };
    if !helps {
        text += &format!(", but something else in your configuration needs {it} as well");
    }
    if !text.is_empty() {
        text.push('.');
    }
    Some(Found { programs, helps, text })
}

/// Whether a recipe takes in all packages of the system or of a user, whatever they are.
fn gathers(path: &str, needs: &Needs, places: &[Vec<Option<String>>]) -> bool {
    let Some(parts) = needs.get(path) else { return false };
    let has_most = |place: &Vec<Option<String>>| {
        let own = place.iter().flatten().filter(|package| parts.contains(package)).count();
        place.len() >= FEW && own * 2 > place.len()
    };
    store::is_choice(store::split_name(path).0)
        || path.trim_end_matches(".drv").ends_with(store::COMPLETIONS)
        || places.iter().any(has_most)
}

fn is_same_package(one: &str, other: &str) -> bool {
    store::split_name(one).0 == store::split_name(other).0
}

/// The package that leads from a program to what does not work, if it says something that the other two names do not.
fn through(program: &Culprit, way: &[&str]) -> Option<String> {
    let (last, between) = way.split_last()?;
    let own = program.name.rsplit('.').next().unwrap_or_default();
    let is_telling = |path: &&&str| {
        let (name, version) = store::split_name(path);
        !version.is_empty() && !is_same_package(path, last) && !name.contains(own)
    };
    between.iter().skip(1).rev().find(is_telling).map(|path| store::split_name(path).0.to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::{
        engine::{
            ahead::Doubt,
            lists::{List, State},
        },
        util::Scratch,
    };

    const SHARED: &str = "programs.nix";
    const OWN: &str = "hosts/desk/programs.nix";

    fn line(list: &str, is_on: bool, form: Form) -> Line {
        Line { list: list.into(), category: String::new(), is_on, form }
    }

    fn lists(programs: &[(&str, Line)]) -> Lists {
        let mut lists = Lists::default();
        lists.files = [SHARED, OWN].map(|name| List { name: name.into(), ..List::default() }).into();
        for (name, line) in programs {
            match lists.programs.iter_mut().find(|program| program.name == *name) {
                Some(program) => program.others.push(line.clone()),
                None => lists.programs.push(Program {
                    name: name.to_string(),
                    line: line.clone(),
                    others: Vec::new(),
                    state: State::Built,
                }),
            }
        }
        lists
    }

    fn on(names: &[&str]) -> Lists {
        lists(&names.iter().map(|name| (*name, line(SHARED, true, Form::default()))).collect::<Vec<_>>())
    }

    fn change(list: &str, name: &str, action: Action) -> Change {
        Change { list: list.into(), name: name.into(), action }
    }

    fn add() -> Action {
        Action::Add { category: String::new(), is_on: true, form: Form::default() }
    }

    fn task(programs: Vec<Change>) -> Task {
        let updates = BTreeMap::from([("nixpkgs".to_string(), "new".to_string())]);
        Task::Prepare { updates, switches: BTreeMap::new(), programs, despite: vec![Doubt::Disk] }
    }

    fn detour(programs: &[Culprit], changes: Vec<Change>, lists: &Lists) -> Option<(Vec<Way>, Vec<Change>)> {
        let problem = Problem { programs: programs.into(), ..Problem::default() };
        let detour = Detour::of(&problem, &task(changes), lists)?;
        let Task::Prepare { updates, programs, despite, .. } = detour.task else { panic!() };
        assert_eq!((updates.len(), despite), (1, vec![Doubt::Disk]));
        Some((detour.programs.into_iter().map(|(_, way)| way).collect(), programs))
    }

    #[test]
    fn the_same_job_without_a_program() {
        let bottles = [Culprit::new("bottles")];
        let off = |list| change(list, "bottles", Action::Switch(false));
        let (mpv, allow) = (|| change(SHARED, "mpv", add()), || change(OWN, "bottles", Action::Allow));
        let known = on(&["bottles", "vlc"]);
        assert_eq!(detour(&bottles, vec![mpv()], &known), Some((vec![Way::Off], vec![mpv(), off(SHARED)])));
        // What this job was about to bring, it does not bring.
        let new = vec![change(OWN, "bottles", add()), allow(), mpv()];
        assert_eq!(detour(&bottles, new, &on(&["vlc"])), Some((vec![Way::Never], vec![mpv()])));
        let was_off = lists(&[("bottles", line(OWN, false, Form::default()))]);
        let switched = vec![change(OWN, "bottles", Action::Switch(true)), allow(), mpv()];
        assert_eq!(detour(&bottles, switched, &was_off), Some((vec![Way::Off], vec![mpv()])));
        // It is off by now, or it went from one list to another with this job.
        assert_eq!(detour(&bottles, vec![mpv()], &was_off), None);
        let moved = vec![change(SHARED, "bottles", Action::Remove), change(OWN, "bottles", add())];
        let result = [moved.clone(), vec![off(OWN)]].concat();
        assert_eq!(detour(&bottles, moved, &known), Some((vec![Way::Off], result)));
        // One line that is on is enough, so all of them go off.
        let twice = lists(&[SHARED, OWN].map(|list| ("bottles", line(list, true, Form::default()))));
        assert_eq!(detour(&bottles, vec![], &twice), Some((vec![Way::Off], vec![off(OWN), off(SHARED)])));
        let gone = [Culprit { name: "adb".into(), is_gone: true }];
        let module = lists(&[("adb", line(SHARED, true, Form::Module))]);
        let result = Some((vec![Way::Gone], vec![change(SHARED, "adb", Action::Remove)]));
        assert_eq!(detour(&gone, vec![], &module), result);
        assert_eq!(Detour::of(&Problem::default(), &task(vec![]), &known), None);
        let problem = Problem { programs: bottles.into(), ..Problem::default() };
        assert_eq!(Detour::of(&problem, &Task::CleanUp, &known), None);
    }

    #[test]
    fn what_is_chosen_goes_along() {
        let known = on(&["bottles", "vlc", "adb"]);
        let wish = |line: Option<Line>| Wish { line, allow: Some("x".into()) };
        let mut wanted = Wanted::default();
        wanted.programs.insert("new".into(), wish(Some(line(OWN, true, Form::default()))));
        wanted.programs.insert("vlc".into(), wish(Some(line(OWN, true, Form::Module))));
        let ways = [("bottles", Way::Off), ("vlc", Way::Off), ("adb", Way::Gone), ("new", Way::Never)];
        let programs = ways.map(|(name, way)| (name.to_string(), way));
        let detour = |programs: &[(String, Way)]| Detour { task: Task::Unknown, programs: programs.into() };
        detour(&programs).choose(&mut wanted, &known);
        let chosen: Vec<_> = wanted.programs.into_iter().map(|(name, wish)| (name, wish.line)).collect();
        let off = |list, form| Some(line(list, false, form));
        let expected =
            [("adb", None), ("bottles", off(SHARED, Form::default())), ("vlc", off(OWN, Form::Module))];
        assert_eq!(chosen, expected.map(|(name, line)| (name.to_string(), line)));
        let texts =
            [&programs[..1], &programs[..2], &programs[2..3], &programs].map(|some| detour(some).text());
        assert_eq!(
            texts,
            [
                "Switch off bottles and go on",
                "Switch off 2 programs and go on",
                "Go on without adb",
                "Go on without 4 programs"
            ]
        );
    }

    fn drv(name: &str) -> String {
        format!("{}{}-{name}.drv", store::STORE, "a".repeat(32))
    }

    /// "bottles-51 > unar-1 gnustep-base-1" is a recipe with what it needs.
    fn needs(lines: &[&str]) -> Needs {
        let part = |line: &&str| {
            let (name, needs) = line.split_once(" >").unwrap_or((line, ""));
            (drv(name), needs.split_whitespace().map(drv).collect())
        };
        lines.iter().map(part).collect()
    }

    /// Asks with a list in which each program has these recipes. An empty name is something that Nix refuses.
    fn answer(programs: &[(&str, &[&str])], others: &[&str]) -> Answer {
        let recipe = |name: &&str| Some(if name.is_empty() { String::new() } else { drv(name) });
        let told = |(_, recipes): &(&str, &[&str])| Told {
            name: recipes.first().filter(|name| !name.is_empty()).map(|name| name.to_string()),
            recipes: recipes.iter().map(recipe).collect(),
        };
        let all = programs.iter().flat_map(|(_, recipes)| recipes.iter()).chain(others);
        Answer {
            works: true,
            told: programs.iter().map(told).collect(),
            places: vec![all.map(recipe).collect()],
        }
    }

    const SYSTEM: [&str; 7] = [
        "nixos-system-desk-1 > etc man-paths",
        "etc > system-path system_fish-completions",
        "system-path > vlc-3 bottles-51 hello-2 mpv-1",
        "man-paths > vlc-3 bottles-51 hello-2 mpv-1",
        "system_fish-completions > bottles-51_fish-completions",
        "bottles-51_fish-completions > bottles-51",
        "bottles-51",
    ];

    fn failed(
        stuck: &[&str],
        more: &[&str],
        modules: &[&str],
        answer: &Answer,
    ) -> Option<(String, bool, String)> {
        let names: Vec<String> = answer
            .told
            .iter()
            .map(|told| store::split_name(&drv(told.name.as_deref().unwrap())).0.to_string())
            .collect();
        let form = |name: &str| if modules.contains(&name) { Form::Module } else { Form::default() };
        let known =
            lists(&names.iter().map(|name| (&**name, line(SHARED, true, form(name)))).collect::<Vec<_>>());
        let stuck: Vec<String> = stuck.iter().map(|name| drv(name)).collect();
        let needs = needs(&[&SYSTEM[..], more].concat());
        let found = needed(&drv(&SYSTEM[0][..19]), &stuck, &needs, &Asked::all(&known), answer)?;
        Some((all_names(&found.programs), found.helps, found.text))
    }

    #[test]
    fn who_needs_what_was_not_built() {
        let chain =
            ["bottles-51 > bottles-unwrapped-51", "bottles-unwrapped-51 > unar-1", "unar-1 > gnustep-base-1"];
        let says = |names: &str, helps: bool, text: &str| Some((names.to_string(), helps, text.to_string()));
        let programs: [(&str, &[&str]); 2] = [("bottles", &["bottles-51"]), ("vlc", &["vlc-3"])];
        let known = answer(&programs, &["hello-2", "mpv-1"]);
        let through = says("bottles", true, "bottles needs it, through unar.");
        assert_eq!(failed(&["gnustep-base-1"], &chain, &[], &known), through);
        assert_eq!(failed(&["bottles-51"], &[], &[], &known), says("bottles", true, ""));
        assert_eq!(failed(&["hello-2"], &[], &[], &known), None);
        let both = [&chain[..], &["vlc-3 > gnustep-base-1"]].concat();
        let text = "bottles and vlc need it.";
        assert_eq!(failed(&["gnustep-base-1"], &both, &[], &known), says("bottles and vlc", true, text));

        // Something else needs it: another package, a service, or the same package from another file.
        let but = "but something else in your configuration needs it as well.";
        let text = format!("bottles needs it, through unar, {but}");
        for more in ["mpv-1 > unar-1", "etc > system-path unit-files", "man-paths > gnustep-base-1"] {
            let more = [&chain[..], &[more, "unit-files > unar-1"]].concat();
            assert_eq!(
                failed(&["gnustep-base-1"], &more, &[], &known),
                says("bottles", false, &text),
                "{more:?}"
            );
        }
        let twice = answer(&programs, &["hello-2", "bottles-51"]);
        let text = format!("bottles is in your list, {but}");
        assert_eq!(failed(&["bottles-51"], &[], &[], &twice), says("bottles", false, &text));

        // A module takes its wrapper with it, and a package does not.
        let wrapper = ["etc > system-path unit-files", "unit-files > wrapper-1", "wrapper-1 > bottles-51"];
        assert_eq!(failed(&["bottles-51"], &wrapper, &["bottles"], &known), says("bottles", true, ""));
        assert!(!failed(&["bottles-51"], &wrapper, &[], &known).unwrap().1);
    }

    #[test]
    fn who_keeps_nix_from_reading() {
        let known = on(&["marked", "holey", "vlc"]);
        let (lines, no) = (Asked::all(&known), |_: &Asked| false);
        let programs: [(&str, &[&str]); 3] = [("holey", &[""]), ("marked", &[""]), ("vlc", &["vlc-3"])];
        let programs =
            lines.iter().map(|one| *programs.iter().find(|(name, _)| *name == one.program.name).unwrap());
        let programs: Vec<_> = programs.collect();
        let read = answer(&programs, &["hello-2"]);
        let told = |found: Option<Found>| found.map(|one| (all_names(&one.programs), one.helps, one.text));
        let says = |names: &str, helps: bool, text: &str| Some((names.to_string(), helps, text.to_string()));
        let (nowhere, title) = (Spot::default(), "Refusing to evaluate package 'marked' in here");
        let also = "holey does not work with these sources either.";
        assert_eq!(told(stopped(title, &nowhere, &lines, &read, no)), says("marked and holey", true, also));
        // The name of something that it needs, or no name at all.
        let title = "Refusing to evaluate package 'old-hello-2' in here";
        assert_eq!(told(stopped(title, &nowhere, &lines, &read, no)), None);
        let it = |one: &Asked| one.program.name == "holey";
        let text = "holey needs it. marked does not work with these sources either.";
        assert_eq!(told(stopped(title, &nowhere, &lines, &read, it)), says("holey and marked", true, text));
        let in_list = Spot { is_in_list: true, ..Spot::default() };
        let text = "It comes from marked and holey.";
        assert_eq!(told(stopped(title, &in_list, &lines, &read, no)), says("marked and holey", true, text));
        // The line says it, also if Nix does not answer.
        let here = Spot { program: Some("vlc".into()), ..in_list };
        assert_eq!(told(stopped(title, &here, &lines, &Answer::default(), no)), says("vlc", true, ""));

        let elsewhere = Spot { is_elsewhere: true, ..Spot::default() };
        let title = "Refusing to evaluate package 'marked' in here";
        assert!(!stopped(title, &elsewhere, &lines, &read, no).unwrap().helps);
        let one_more = answer(&programs, &["hello-2", ""]);
        let found = stopped(title, &nowhere, &lines, &one_more, no).unwrap();
        assert_eq!((all_names(&found.programs), found.helps), ("marked".to_string(), false));
        assert!(found.text.starts_with("marked is in your list, but something else"), "{}", found.text);
    }

    #[test]
    fn where_nix_was_in_the_configuration() {
        let scratch = Scratch::new("without");
        let place = Place { folder: scratch.0.join("nixos"), host: "desk".into() };
        fs::create_dir_all(&place.folder).unwrap();
        let text = "# nix-manager: programs\n{ pkgs, ... }:\n{\n  environment.systemPackages = with pkgs; [\n    vlc # ü\n    kdePackages.nothing\n  ];\n}\n";
        fs::write(place.folder.join(SHARED), text).unwrap();
        let known = on(&["vlc", "kdePackages.nothing"]);
        let source = format!("{}{}-source", store::STORE, "a".repeat(32));
        let own = place.folder.display().to_string();
        let spot = |trace: &str, error: &str| {
            let spot = Spot::of(trace, error, &known, &place);
            (spot.program, spot.is_in_list, spot.is_elsewhere)
        };
        let nothing = Some("kdePackages.nothing".to_string());
        // The configuration can be a folder in something larger.
        for file in
            [format!("{own}/{SHARED}"), format!("{source}/{SHARED}"), format!("{source}/nixos/{SHARED}")]
        {
            let error = format!("attribute 'nothing' missing\n       at {file}:6:5:\n            5|     vlc");
            assert_eq!(spot("", &error), (nothing.clone(), true, false), "{file}");
        }
        assert_eq!(
            spot("", &format!("undefined variable 'x'\nat {source}/host.nix:6:5:")),
            (None, false, true)
        );
        let from = |file: &str| format!("… while evaluating definitions from `{file}':\n\n");
        assert_eq!(spot(&from(&format!("{source}/{SHARED}")), "gone"), (None, true, false));
        assert_eq!(spot(&from(&format!("{source}/host.nix")), "gone"), (None, false, true));
        assert!(!spot(&from(&format!("{source}/nixos/modules/config/fonts.nix")), "gone").1);

        let known = lists(&[
            ("adb", line(SHARED, true, Form::Module)),
            ("nothing", line(SHARED, true, Form::Module)),
        ]);
        let found = |error: &str| {
            let found = gone(error, &known, &place)?;
            assert!(found.programs.iter().all(|one| one.is_gone));
            Some((names(&found.programs), found.helps, found.text))
        };
        let unknown = |file: &str| {
            format!(
                "The option `programs.nothing' does not exist. Definition values:\n- In `{source}/{file}':\n    {{ }}"
            )
        };
        assert_eq!(found(&unknown(SHARED)), Some(("nothing".into(), true, String::new())));
        assert_eq!(found(&unknown("host.nix")), None);
        let old = |option: &str, file: &str| {
            format!(
                "- The option definition `{option}' in `{source}/{file}' no longer has any effect; please remove it.\nIt is old.\n\n"
            )
        };
        let failed = |points: &[String]| found(&format!("\nFailed assertions:\n{}", points.concat()));
        let adb = old("programs.adb", SHARED);
        assert_eq!(failed(std::slice::from_ref(&adb)), Some(("adb".into(), true, String::new())));
        let text = "So is what switches on nothing.".to_string();
        let two = [adb.clone(), old("programs.nothing.enable", SHARED)];
        assert_eq!(failed(&two), Some(("adb and nothing".into(), true, text)));
        assert!(!failed(&[adb, old("sound.enable", "host.nix")]).unwrap().1);
        assert_eq!(failed(&["- Something else is wrong".to_string()]), None);
    }

    #[test]
    fn what_a_problem_says_then() {
        let clues = Clues { waiting: " 6 other packages wait for it.".into(), ..Clues::default() };
        let problem = Problem::new("gnustep-base could not be built", "Wait.")
            .because("It ended with exit code 2. 6 other packages wait for it.");
        let programs = vec![Culprit::new("bottles"), Culprit::new("vlc"), Culprit::new("mpv")];
        let tell = |helps: bool| {
            let found = Found { programs: programs.clone(), helps, text: "They need it.".into() };
            found.tell(problem.clone(), &clues)
        };
        let (yes, no) = (tell(true), tell(false));
        assert_eq!(
            (&yes.reason, &no.reason),
            (&no.reason, &"It ended with exit code 2. They need it.".to_string())
        );
        assert_eq!(&*yes.advice, "Wait. Everything else can go on without bottles, vlc and mpv.");
        assert_eq!((&*no.advice, no.programs.len()), ("Wait.", 0));
        // It is kept in the history, where older ones do not have it.
        let written = serde_json::to_string(&yes).unwrap();
        let read: Problem = serde_json::from_str(&written).unwrap();
        assert_eq!(*read.programs, *programs);
        assert_eq!(serde_json::from_str::<Problem>(r#"{ "title": "Old" }"#).unwrap().programs.len(), 0);
    }
}
