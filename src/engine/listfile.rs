//! The text of one list of programs, such as `programs.nix`. It is a module for NixOS like any other, so it works
//! without this program too. Most programs are a package in the list, and a few are switched on by a module of NixOS,
//! such as `programs.steam.enable = true;`. A change touches only the line of one program. Then the text is read again,
//! and counts only if nothing but this change is different.

use std::{collections::BTreeSet, ops::Range};

use rnix::{NodeOrToken, Root, SyntaxKind, SyntaxNode, SyntaxToken};
use serde::{Deserialize, Serialize};

use super::explain::Problem;

/// The line that makes a file a list of this program. Nothing else is ever changed.
pub const MARK: &str = "# nix-manager: programs";
/// Stands before a program that is in the list but not in the system.
const OFF: &str = "off:";
/// Where a list can stand.
const PLACES: [&str; 2] = ["environment.systemPackages", "home.packages"];
/// Holds names of packages that are allowed although they are not free.
const ALLOWANCE: &str = "nixpkgs.config.allowUnfreePackages";
/// A remark that is longer is no name of a category.
const LONGEST: usize = 40;
const STEP: &str = "  ";
/// Modules of NixOS for programs start with it, and `.enable` switches them on.
const MODULES: &str = "programs.";

/// Another release of Nixpkgs than the one of the system. It is a set of packages with this name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Release {
    Stable,
    Unstable,
}

impl Release {
    pub const ALL: [Self; 2] = [Self::Stable, Self::Unstable];

    pub fn name(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Unstable => "unstable",
        }
    }
}

/// How a program is written down.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Form {
    /// In the list, from the packages of the system or from another release.
    Package(Option<Release>),
    /// By a module of NixOS such as `programs.steam`, which does more than to install it.
    Module,
}

impl Form {
    pub fn release(&self) -> Option<Release> {
        match self {
            Self::Package(release) => *release,
            Self::Module => None,
        }
    }
}

impl Default for Form {
    fn default() -> Self {
        Self::Package(None)
    }
}

/// A line for a program.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    /// Empty for a line above all categories.
    pub category: String,
    /// Such as `kdePackages.kate`, without quotes.
    pub name: String,
    pub is_on: bool,
    pub form: Form,
}

/// What a list says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Content {
    /// In the order of the text, also empty ones.
    pub categories: Vec<String>,
    /// In the order of the text.
    pub entries: Vec<Entry>,
    /// Packages that are allowed although they are not free.
    pub allowed: BTreeSet<String>,
    /// It is for one user only. The system does not say what is in such a list.
    pub is_of_user: bool,
}

/// What should happen to a program in one of the lists.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// The list, by its place in the configuration, such as `hosts/desk/programs.nix`.
    pub list: String,
    /// The program, such as `kdePackages.kate`.
    pub name: String,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Action {
    /// A new line.
    Add {
        category: String,
        is_on: bool,
        #[serde(default)]
        form: Form,
    },
    Switch(bool),
    Remove,
    Move {
        category: String,
    },
    /// Writes it down in another way.
    Turn(Form),
    /// Allows a package that is not free. It is meant by its name without the version, not by its attribute.
    Allow,
}

impl Action {
    /// What was done, in a word or two.
    pub fn text(&self) -> String {
        match self {
            Self::Add { is_on: true, .. } => "added".into(),
            Self::Add { is_on: false, .. } => "added, but off".into(),
            Self::Switch(true) => "switched on".into(),
            Self::Switch(false) => "switched off".into(),
            Self::Remove => "removed".into(),
            Self::Move { category } => format!("moved to {category}"),
            Self::Turn(Form::Package(Some(release))) => format!("from the {} release", release.name()),
            Self::Turn(Form::Package(None)) => "from the release of the system".into(),
            Self::Turn(Form::Module) => "set up by NixOS".into(),
            Self::Allow => "allowed, although it is not free".into(),
        }
    }
}

/// The program that a line of a list is about, also if it is off.
pub fn program_of(line: &str) -> Option<String> {
    let line = line.trim();
    if let Some(module) = line.strip_prefix(MODULES) {
        return plain_name(module.split_once(".enable")?.0);
    }
    let name = switched_off(line).map_or(line, |(_, name)| name);
    let name = name.split([' ', '#']).next().unwrap_or_default();
    plain_name(split_release(name.strip_prefix("pkgs.").unwrap_or(name)).1)
}

/// The program that stands at a place in the text of a list, counted from 1 as Nix does. It has to be on.
pub fn program_at(list: &str, text: &str, line: usize, column: usize) -> Option<String> {
    let above: usize = text.split_inclusive('\n').take(line.checked_sub(1)?).map(str::len).sum();
    let at = above + column.checked_sub(1)?;
    let items = Layout::of(list, text).ok()?.items;
    let item = items.into_iter().find(|item| item.entry.is_on && item.word.contains(&at))?;
    Some(item.entry.name)
}

/// Whether a text wants to be a list of this program.
pub fn is_marked(text: &str) -> bool {
    text.lines()
        .map(str::trim)
        .take_while(|line| line.is_empty() || line.starts_with('#'))
        .any(|line| line == MARK)
}

/// An empty list.
pub fn empty() -> String {
    format!(
        "{MARK}\n\
         # One program in each line. A line such as \"# Games\" is a category, and \"# off:\" before a program\n\
         # leaves it out. Nix Manager changes this file, and so can you.\n\
         {{ pkgs, ... }}:\n{{\n{STEP}environment.systemPackages = with pkgs; [\n{STEP}];\n}}\n"
    )
}

/// A program in the text.
#[derive(Clone, Debug)]
struct Item {
    entry: Entry,
    /// Its name, or everything from `#` on if it is off. For a module, everything up to the semicolon.
    word: Range<usize>,
    /// Where its name starts. For a module, where it says `true` or `false`.
    name: usize,
}

/// Where everything stands in the text.
#[derive(Debug, Default)]
struct Layout {
    /// The list with its brackets.
    list: Range<usize>,
    /// The whole line of the list, from its name to the semicolon.
    binding: Range<usize>,
    /// Those in the list, then those with a module.
    items: Vec<Item>,
    /// Whatever is in the list without being a plain name, such as `(callPackage ./mine.nix { })`.
    others: Vec<(String, Range<usize>)>,
    /// The categories in the list.
    headers: Vec<(String, Range<usize>)>,
    /// The categories of the modules below it.
    captions: Vec<(String, Range<usize>)>,
    is_of_user: bool,
    /// The names that are allowed, and the brackets around them.
    allowed: Vec<(String, Range<usize>)>,
    allowance: Option<Range<usize>>,
    /// Everything outside of the two lists, without spaces and remarks.
    rest: String,
}

/// All that a list means, to compare it before and after a change.
#[derive(Clone, Debug, Default, PartialEq)]
struct Meaning {
    entries: Vec<Entry>,
    others: Vec<String>,
    allowed: BTreeSet<String>,
    rest: String,
}

fn range(node: &SyntaxNode) -> Range<usize> {
    node.text_range().into()
}

/// Goes through brackets and `with`, and says which set of packages counts inside.
fn inner(value: SyntaxNode) -> Option<SyntaxNode> {
    match value.kind() {
        SyntaxKind::NODE_LIST => Some(value),
        SyntaxKind::NODE_PAREN => inner(value.first_child()?),
        SyntaxKind::NODE_WITH if value.first_child()?.text() == "pkgs" => inner(value.last_child()?),
        _ => None,
    }
}

/// The name of an option, with all sets that it stands in.
fn option(binding: &SyntaxNode) -> String {
    let is_binding = |node: &SyntaxNode| node.kind() == SyntaxKind::NODE_ATTRPATH_VALUE;
    let own = |node: SyntaxNode| Some(node.first_child()?.text().to_string());
    let mut parts: Vec<String> = binding.ancestors().filter(is_binding).filter_map(own).collect();
    parts.reverse();
    let name = parts.join(".");
    name.strip_prefix("config.").unwrap_or(&name).to_string()
}

fn is_place(option: &str) -> bool {
    let of_user = option.strip_prefix("users.users.").and_then(|rest| rest.strip_suffix(".packages"));
    PLACES.contains(&option) || of_user.is_some_and(|user| !user.contains('.'))
}

impl Layout {
    fn of(name: &str, text: &str) -> Result<Self, Problem> {
        let tree = Root::parse(text);
        if let Some(error) = tree.errors().first() {
            return Err(mistake(name, text, &error.to_string()));
        }
        let root = tree.syntax();
        let mut layout = Self::default();
        let (mut list, mut allowance) = (None, None);
        for binding in root.descendants().filter(|node| node.kind() == SyntaxKind::NODE_ATTRPATH_VALUE) {
            let option = option(&binding);
            let is_list = is_place(&option);
            if !is_list && option != ALLOWANCE {
                continue;
            }
            let found = binding.last_child().and_then(inner);
            layout.is_of_user |= is_list && option != PLACES[0];
            let place = if is_list { &mut list } else { &mut allowance };
            if place.is_some() || found.is_none() && is_list {
                return Err(no_plain_list(name));
            }
            *place = found.map(|found| (binding, found));
        }
        let (binding, list) = list.ok_or_else(|| no_plain_list(name))?;
        layout.binding = range(&binding);
        layout.list = range(&list);
        layout.read_list(text, &list);
        let modules = layout.read_modules(text, &binding);
        if let Some((_, names)) = &allowance {
            layout.allowance = Some(range(names));
            layout.allowed = names.children().map(|one| (one.text().to_string(), range(&one))).collect();
        }
        let own: Vec<SyntaxNode> =
            modules.into_iter().chain([list]).chain(allowance.map(|(binding, _)| binding)).collect();
        let is_own =
            |token: &SyntaxToken| own.iter().any(|own| own.text_range().contains_range(token.text_range()));
        let tokens = root.descendants_with_tokens().filter_map(NodeOrToken::into_token);
        let words = tokens.filter(|token| !token.kind().is_trivia() && !is_own(token));
        layout.rest = words.map(|token| token.text().to_string()).collect::<Vec<_>>().join(" ");
        Ok(layout)
    }

    fn read_list(&mut self, text: &str, list: &SyntaxNode) {
        let mut category = String::new();
        for part in list.children_with_tokens() {
            let place: Range<usize> = part.text_range().into();
            let entry = |name: &str, is_on| {
                let (release, name) = split_release(name.strip_prefix("pkgs.").unwrap_or(name));
                let (name, form) = (plain_name(name)?, Form::Package(release));
                Some(Entry { category: category.clone(), name, is_on, form })
            };
            match part {
                NodeOrToken::Node(node) => {
                    let words = node.text().to_string();
                    match entry(&words, true) {
                        Some(entry) => self.items.push(Item { entry, name: place.start, word: place }),
                        None => self.others.push((words, place)),
                    }
                }
                NodeOrToken::Token(token) if token.kind() == SyntaxKind::TOKEN_COMMENT => {
                    let off = switched_off(token.text());
                    if let Some((at, entry)) = off.and_then(|(at, name)| Some((at, entry(name, false)?))) {
                        self.items.push(Item { entry, name: place.start + at, word: place });
                    } else if let Some(name) = heading(text, &place) {
                        category = name.to_string();
                        self.headers.push((category.clone(), place));
                    }
                }
                NodeOrToken::Token(_) => {}
            }
        }
    }

    /// Finds what is switched on by a module next to the list, and says which lines that are.
    fn read_modules(&mut self, text: &str, list: &SyntaxNode) -> Vec<SyntaxNode> {
        let is_binding = |node: &SyntaxNode| node.kind() == SyntaxKind::NODE_ATTRPATH_VALUE;
        let is_config = |node: &SyntaxNode| node.first_child().is_some_and(|name| name.text() == "config");
        let outer = list.ancestors().filter(|node| is_binding(node) && !is_config(node)).last();
        let Some(all) = outer.and_then(|outer| outer.parent()) else { return Vec::new() };
        let (mut caption, mut found) = (None, Vec::new());
        for part in all.children_with_tokens() {
            let place: Range<usize> = part.text_range().into();
            match part {
                NodeOrToken::Token(token) if token.kind() == SyntaxKind::TOKEN_COMMENT => {
                    if let Some(name) = heading(text, &place) {
                        caption = Some((name.to_string(), place));
                    }
                }
                NodeOrToken::Token(_) => {}
                NodeOrToken::Node(node) => {
                    let Some((name, value)) = module(&node) else {
                        caption = None;
                        continue;
                    };
                    if let Some(caption) = caption.as_ref().filter(|one| !self.captions.contains(one)) {
                        self.captions.push(caption.clone());
                    }
                    let category = caption.as_ref().map(|(name, _)| name.clone()).unwrap_or_default();
                    let entry = Entry { category, name, is_on: value.text() == "true", form: Form::Module };
                    self.items.push(Item { entry, word: place, name: range(&value).start });
                    found.push(node);
                }
            }
        }
        found
    }

    fn meaning(&self) -> Meaning {
        let mut entries: Vec<Entry> = self.items.iter().map(|item| item.entry.clone()).collect();
        entries.sort();
        Meaning {
            entries,
            others: self.others.iter().map(|(words, _)| words.clone()).collect(),
            allowed: self.allowed(),
            rest: self.rest.clone(),
        }
    }

    fn allowed(&self) -> BTreeSet<String> {
        self.allowed.iter().map(|(name, _)| name.trim_matches('"').to_string()).collect()
    }
}

/// `programs.steam.enable = true;` is the program `steam`. Gives back where it says `true` as well.
fn module(binding: &SyntaxNode) -> Option<(String, SyntaxNode)> {
    let (path, value) = (binding.first_child()?.text().to_string(), binding.last_child()?);
    let name = plain_name(path.strip_prefix(MODULES)?.strip_suffix(".enable")?)?;
    let is_switch = value.text() == "true" || value.text() == "false";
    (is_switch && !name.contains('.')).then_some((name, value))
}

/// The release that a name starts with, and the rest of it.
fn split_release(name: &str) -> (Option<Release>, &str) {
    let of = |release: Release| Some((release, name.strip_prefix(release.name())?.strip_prefix('.')?));
    let found = Release::ALL.into_iter().find_map(of);
    found.map_or((None, name), |(release, name)| (Some(release), name))
}

/// "# off: lutris # too large" is a program that is off. Says where its name starts.
fn switched_off(remark: &str) -> Option<(usize, &str)> {
    let words = remark.strip_prefix('#')?.trim_start().strip_prefix(OFF)?.trim_start();
    let name = words.split('#').next().unwrap_or_default().trim();
    (!name.is_empty()).then_some((remark.len() - words.len(), name))
}

/// A short remark is the name of a category if there is an empty line above it, or the start of the list.
fn heading<'a>(text: &'a str, place: &Range<usize>) -> Option<&'a str> {
    let name = text[place.clone()].trim_start_matches('#').trim();
    let above = text[..place.start].trim_end();
    let breaks = text[above.len()..place.start].matches('\n').count();
    let is_name = !name.is_empty() && name.chars().count() <= LONGEST;
    (is_name && (breaks > 1 || breaks == 1 && above.ends_with(['[', '{']))).then_some(name)
}

pub fn read(list: &str, text: &str) -> Result<Content, Problem> {
    let layout = Layout::of(list, text)?;
    let mut categories: Vec<String> = Vec::new();
    for (name, _) in layout.headers.iter().chain(&layout.captions) {
        if !categories.contains(name) {
            categories.push(name.clone());
        }
    }
    let (allowed, is_of_user) = (layout.allowed(), layout.is_of_user);
    let entries = layout.items.into_iter().map(|item| item.entry).collect();
    Ok(Content { categories, entries, allowed, is_of_user })
}

fn mistake(list: &str, text: &str, error: &str) -> Problem {
    // The parser names the place by its distance from the start: "unexpected token at 12..13".
    let digits = |word: &str| word.split("..").next().and_then(|start| start.parse::<usize>().ok());
    let start = error.split([' ', ',']).find_map(digits);
    let number = start.map(|start| text.bytes().take(start).filter(|byte| *byte == b'\n').count());
    let problem = Problem::new(format!("{list} has a mistake"), "Correct the file, then try again.");
    let problem = match number {
        Some(number) => problem
            .because(format!("Line {} cannot be read.", number + 1))
            .showing(text.lines().nth(number).unwrap_or_default().trim()),
        None => problem.because("It ends too early, or a bracket is missing."),
    };
    problem.after_change()
}

fn no_plain_list(list: &str) -> Problem {
    let advice = "It has to hold one list: “environment.systemPackages = with pkgs; [ … ];”.";
    Problem::new(format!("{list} has no plain list of programs"), advice)
}

/// The text with one change. Everything that has nothing to do with it stays letter by letter.
pub fn change(text: &str, change: &Change) -> Result<String, Problem> {
    let mut draft = Draft::new(&change.list, text)?;
    let name = || plain_name(&change.name).ok_or_else(|| no_name(&change.name));
    match &change.action {
        Action::Add { category, is_on, form } => {
            let (name, category) = (name()?, plain_category(category)?);
            if !draft.find(&name)?.is_empty() {
                let advice = format!("Look for it in {}, and switch it on there.", change.list);
                return Err(Problem::new(format!("{name} is in this list already"), advice));
            }
            let entry = Entry { category: category.into(), name, is_on: *is_on, form: form.clone() };
            draft.insert(entry, "")?;
        }
        Action::Switch(is_on) => {
            for item in draft.meant(change)?.iter().filter(|item| item.entry.is_on != *is_on) {
                draft.switch(item, *is_on)?;
            }
        }
        Action::Remove => {
            for item in draft.meant(change)? {
                draft.remove(&item)?;
            }
        }
        Action::Move { category } => {
            let category = plain_category(category)?;
            if draft.meant(change)?.iter().any(|item| item.entry.category != category) {
                draft.replace(change, |entry| entry.category = category.into())?;
            }
        }
        Action::Turn(form) => {
            let is_module = |form: &Form| *form == Form::Module;
            let mut items = draft.meant(change)?;
            items.retain(|item| item.entry.form != *form);
            if items.iter().any(|item| is_module(&item.entry.form) != is_module(form)) {
                draft.replace(change, |entry| entry.form = form.clone())?;
            } else {
                items.iter().for_each(|item| draft.take_from(item, form));
            }
        }
        Action::Allow => draft.allow(&name()?)?,
    }
    if Layout::of(&change.list, &draft.text).is_ok_and(|layout| layout.meaning() == draft.wanted()) {
        Ok(draft.text)
    } else {
        Err(refusal(change))
    }
}

/// A text while it is changed, and next to it what it has to mean afterwards. Nothing in here has to be careful with
/// strange forms, because the two are compared in the end.
struct Draft<'a> {
    list: &'a str,
    text: String,
    wanted: Meaning,
}

impl<'a> Draft<'a> {
    fn new(list: &'a str, text: &str) -> Result<Self, Problem> {
        Ok(Self { list, text: text.into(), wanted: Layout::of(list, text)?.meaning() })
    }

    fn wanted(&self) -> Meaning {
        let mut wanted = self.wanted.clone();
        wanted.entries.sort();
        wanted
    }

    fn layout(&self) -> Result<Layout, Problem> {
        Layout::of(self.list, &self.text)
    }

    /// From the end of the text to its start, so that a change does not move the others.
    fn find(&self, name: &str) -> Result<Vec<Item>, Problem> {
        let mut items = self.layout()?.items;
        items.retain(|item| item.entry.name == name);
        items.sort_by_key(|item| std::cmp::Reverse(item.word.start));
        Ok(items)
    }

    /// All lines for the program that is meant. More than one is a mistake, and the change is for all of them.
    fn meant(&self, change: &Change) -> Result<Vec<Item>, Problem> {
        let items = self.find(&change.name)?;
        if items.is_empty() {
            let advice = format!("Somebody has changed {} in the meantime.", change.list);
            return Err(Problem::new(format!("{} is not in this list", change.name), advice));
        }
        Ok(items)
    }

    fn end(&self) -> &'static str {
        if self.text.contains("\r\n") { "\r\n" } else { "\n" }
    }

    fn line_start(&self, at: usize) -> usize {
        self.text[..at].rfind('\n').map_or(0, |at| at + 1)
    }

    /// Where the next line starts.
    fn line_end(&self, at: usize) -> usize {
        self.text[at..].find('\n').map_or(self.text.len(), |found| at + found + 1)
    }

    /// The spaces at the start of a line.
    fn margin(&self, at: usize) -> String {
        self.text[self.line_start(at)..at].chars().take_while(|letter| letter.is_whitespace()).collect()
    }

    /// Whether it has a line for itself. A remark behind it belongs to it.
    fn is_alone(&self, item: &Item) -> bool {
        let before = &self.text[self.line_start(item.word.start)..item.word.start];
        let after = self.text[item.word.end..self.line_end(item.word.end)].trim();
        before.trim().is_empty() && (after.is_empty() || after.starts_with('#'))
    }

    /// What somebody has written behind it.
    fn remark(&self, item: &Item) -> String {
        if !self.is_alone(item) {
            return String::new();
        }
        let line = &self.text[item.name..self.line_end(item.word.end)];
        line.find('#').map(|at| line[at..].trim_end().to_string()).unwrap_or_default()
    }

    /// Gives each program of a list in one line a line of its own.
    fn spread(&mut self) -> Result<(), Problem> {
        let layout = self.layout()?;
        let is_long = self.text[layout.list.clone()].contains('\n');
        if is_long {
            // There has to be a line that ends with the bracket.
            let last = layout.list.end - 1;
            let before = &self.text[self.line_start(last)..last];
            if !before.trim().is_empty() {
                let line = format!("{}{}", self.end(), self.margin(layout.binding.start));
                self.text.insert_str(before.trim_end().len() + self.line_start(last), &line);
            }
            return Ok(());
        }
        let (end, margin) = (self.end(), self.margin(layout.binding.start));
        let items = layout.items.iter().map(|item| item.word.clone());
        let mut words: Vec<Range<usize>> =
            items.chain(layout.others.iter().map(|(_, place)| place.clone())).collect();
        words.sort_by_key(|word| word.start);
        let lines = words.into_iter().map(|word| format!("{margin}{STEP}{}{end}", &self.text[word]));
        let list = format!("[{end}{}{margin}]", lines.collect::<String>());
        self.text.replace_range(layout.list, &list);
        Ok(())
    }

    /// Changes what is wanted for one line.
    fn mean(&mut self, old: &Entry, new: Option<Entry>) {
        if let Some(at) = self.wanted.entries.iter().position(|entry| entry == old) {
            self.wanted.entries.remove(at);
        }
        self.wanted.entries.extend(new);
    }

    /// Takes all lines for a program away and writes one again, in another way.
    fn replace(&mut self, change: &Change, turn: impl FnOnce(&mut Entry)) -> Result<(), Problem> {
        self.spread()?;
        let items = self.meant(change)?;
        // They come from the end, and the first line counts.
        let Some(first) = items.last() else { return Ok(()) };
        let (mut entry, remark) = (first.entry.clone(), self.remark(first));
        turn(&mut entry);
        for item in &items {
            self.remove(item)?;
        }
        self.insert(entry, &remark)
    }

    fn switch(&mut self, item: &Item, is_on: bool) -> Result<(), Problem> {
        let entry = Entry { is_on, ..item.entry.clone() };
        if item.entry.form == Form::Module {
            let old = item.entry.is_on.to_string();
            self.text.replace_range(item.name..item.name + old.len(), &is_on.to_string());
        } else if is_on {
            self.text.replace_range(item.word.start..item.name, "");
        } else if self.is_alone(item) {
            self.text.insert_str(item.word.start, &format!("# {OFF} "));
        } else {
            // Everything behind a remark would be switched off as well.
            self.spread()?;
            let Some(item) = self.find(&item.entry.name)?.into_iter().find(|one| one.entry == item.entry)
            else {
                return Ok(());
            };
            if self.is_alone(&item) {
                self.text.insert_str(item.word.start, &format!("# {OFF} "));
            } else {
                let (margin, word) = (self.margin(item.word.start), self.text[item.word.clone()].to_string());
                self.take_out(&item);
                let place = self.line_end(item.word.start);
                self.text.insert_str(place, &format!("{margin}# {OFF} {word}{}", self.end()));
            }
        }
        self.mean(&item.entry, Some(entry));
        Ok(())
    }

    /// Changes the release in front of a package.
    fn take_from(&mut self, item: &Item, form: &Form) {
        let set = if self.text[item.name..].starts_with("pkgs.") { "pkgs.".len() } else { 0 };
        let start = item.name + set;
        self.text.replace_range(start..start + prefix(&item.entry.form).len(), &prefix(form));
        self.mean(&item.entry, Some(Entry { form: form.clone(), ..item.entry.clone() }));
    }

    /// Takes a word out of a line with others.
    fn take_out(&mut self, item: &Item) {
        let Range { start, end } = item.word;
        let has_space = |text: &str| text.starts_with(' ');
        let end = if has_space(&self.text[end..]) { end + 1 } else { end };
        self.text.replace_range(start..end, "");
    }

    fn remove(&mut self, item: &Item) -> Result<(), Problem> {
        if !self.is_alone(item) {
            self.take_out(item);
        } else {
            let mut start = self.line_start(item.word.start);
            let end = self.line_end(item.word.end);
            let next = self.text[end..self.line_end(end)].trim();
            let layout = self.layout()?;
            let caption = layout.captions.iter().find(|(_, place)| self.line_end(place.end) == start);
            // The name of a category in the list stays, but above other lines it would be a riddle.
            if let Some((_, place)) = caption.filter(|_| next.is_empty() || next.starts_with('}')) {
                start = self.line_start(place.start);
                let above = self.line_start(start.saturating_sub(1));
                start = if self.text[above..start].trim().is_empty() { above } else { start };
            }
            self.text.replace_range(start..end, "");
        }
        self.mean(&item.entry, None);
        Ok(())
    }

    /// Puts a line into its category, in alphabetical order if the others have one. A new category goes to the end.
    fn insert(&mut self, entry: Entry, remark: &str) -> Result<(), Problem> {
        if entry.form == Form::Module {
            return self.insert_module(entry, remark);
        }
        self.spread()?;
        let (layout, end) = (self.layout()?, self.end());
        let margin = format!("{}{STEP}", self.margin(layout.binding.start));
        let header = layout.headers.iter().find(|(name, _)| *name == entry.category);
        // What is above all categories starts right behind the bracket.
        let start =
            if entry.category.is_empty() { Some(layout.list.start) } else { header.map(|one| one.1.end) };
        let is_near = |item: &&Item| item.entry.form != Form::Module && item.entry.category == entry.category;
        let own = layout.items.iter().filter(is_near);
        let is_before = |item: &&Item| item.entry.name.to_lowercase() < entry.name.to_lowercase();
        let last = own.take_while(is_before).last().map(|item| item.word.end);
        let off = if entry.is_on { String::new() } else { format!("# {OFF} ") };
        let has_with = self.text[layout.binding.start..layout.list.start].contains("with");
        let name = written(&entry, has_with);
        let gap = if remark.is_empty() { "" } else { " " };
        let line = format!("{margin}{off}{name}{gap}{remark}{end}");
        match last.or(start) {
            Some(place) => self.text.insert_str(self.line_end(place), &line),
            None => {
                let place = self.line_start(layout.list.end - 1);
                let before = self.text[..place].trim_end_matches([' ', '\t']);
                let is_first = before.trim_end().ends_with('[') || before.ends_with(&end.repeat(2));
                let space = if is_first { "" } else { end };
                self.text.insert_str(place, &format!("{space}{margin}# {}{end}{line}", entry.category));
            }
        }
        self.wanted.entries.push(entry);
        Ok(())
    }

    /// Modules stand below the list, with the names of their categories above them.
    fn insert_module(&mut self, entry: Entry, remark: &str) -> Result<(), Problem> {
        let (layout, end) = (self.layout()?, self.end());
        let margin = self.margin(layout.binding.start);
        let gap = if remark.is_empty() { "" } else { " " };
        let line = format!("{margin}{MODULES}{}.enable = {};{gap}{remark}", part(&entry.name), entry.is_on);
        let modules = || layout.items.iter().filter(|item| item.entry.form == Form::Module);
        let own = modules().filter(|item| item.entry.category == entry.category);
        let is_before = |item: &&Item| item.entry.name.to_lowercase() < entry.name.to_lowercase();
        let last = own.take_while(is_before).last().map(|item| item.word.end);
        let caption = layout.captions.iter().find(|(name, _)| *name == entry.category);
        if let Some(place) = last.or(caption.map(|(_, place)| place.end)) {
            self.text.insert_str(self.line_end(place), &format!("{line}{end}"));
        } else {
            // Without a name, only the list itself can be above it.
            let below = modules().next_back().filter(|_| !entry.category.is_empty());
            let place = self.line_end(below.map_or(layout.binding.end, |item| item.word.end));
            let caption = match entry.category.as_str() {
                "" => String::new(),
                name => format!("{margin}# {name}{end}"),
            };
            self.text.insert_str(place, &format!("{end}{caption}{line}{end}"));
        }
        self.wanted.entries.push(entry);
        Ok(())
    }

    fn allow(&mut self, name: &str) -> Result<(), Problem> {
        let (layout, end) = (self.layout()?, self.end());
        if !self.wanted.allowed.insert(name.into()) {
            return Ok(());
        }
        let margin = self.margin(layout.binding.start);
        let Some(names) = layout.allowance else {
            let text = format!(
                "{end}{end}{margin}# Not free, but allowed{end}{margin}{ALLOWANCE} = [ \"{name}\" ];"
            );
            self.text.insert_str(layout.binding.end, &text);
            return Ok(());
        };
        let last = layout.allowed.last().map(|(_, place)| place.clone());
        let is_long = self.text[names.clone()].contains('\n');
        match last {
            Some(last) if is_long => {
                let line = format!("{}\"{name}\"{end}", self.margin(last.start));
                self.text.insert_str(self.line_end(last.end), &line);
            }
            Some(last) => self.text.insert_str(last.end, &format!(" \"{name}\"")),
            None => self.text.replace_range(names, &format!("[ \"{name}\" ]")),
        }
        Ok(())
    }
}

/// The name of a package as it can stand in a list, or `None`. Names come from a search and could be anything. Some
/// have quotes, as in `emacsPackages."2048-game"`, but nothing can stand for a dot between them.
pub fn plain_name(name: &str) -> Option<String> {
    let plain = |part: &str| {
        let part = part.strip_prefix('"').and_then(|part| part.strip_suffix('"')).unwrap_or(part);
        let is_plain = |letter: char| letter.is_ascii_alphanumeric() || "_-+'@".contains(letter);
        (!part.is_empty() && part.chars().all(is_plain)).then(|| part.to_string())
    };
    Some(name.split('.').map(plain).collect::<Option<Vec<_>>>()?.join("."))
}

/// One part of a name the way Nix reads it. What needs quotes gets them.
fn part(name: &str) -> String {
    const WORDS: [&str; 10] = ["if", "then", "else", "assert", "with", "let", "in", "rec", "inherit", "or"];
    let starts_well = name.starts_with(|letter: char| letter.is_ascii_alphabetic() || letter == '_');
    let is_plain = |letter: char| letter.is_ascii_alphanumeric() || "_-'".contains(letter);
    let is_word = starts_well && name.chars().all(is_plain) && !WORDS.contains(&name);
    if is_word { name.into() } else { format!("\"{name}\"") }
}

fn prefix(form: &Form) -> String {
    match form {
        Form::Package(Some(release)) => format!("{}.", release.name()),
        _ => String::new(),
    }
}

/// The name of a package. Quotes can only be at its start behind `pkgs.`.
fn written(entry: &Entry, has_with: bool) -> String {
    let name = prefix(&entry.form) + &entry.name.split('.').map(part).collect::<Vec<_>>().join(".");
    if has_with && !name.starts_with('"') { name } else { format!("pkgs.{name}") }
}

fn plain_category(category: &str) -> Result<&str, Problem> {
    let name = category.trim();
    let is_usable = name.chars().count() <= LONGEST
        && !name.contains(char::is_control)
        && !name.starts_with('#')
        && !name.starts_with(OFF);
    if is_usable {
        return Ok(name);
    }
    let title = format!("“{}” cannot be a category", category.escape_debug());
    Err(Problem::new(title, "Choose a short name in one line, such as Media."))
}

fn no_name(name: &str) -> Problem {
    Problem::new(
        format!("“{}” cannot stand in a list", name.escape_debug()),
        "Only names of packages can, such as kdePackages.kate.",
    )
}

fn refusal(change: &Change) -> Problem {
    let advice = format!(
        "It is written in a way that only you can change. Open {} and do it there. Nothing was written.",
        change.list
    );
    Problem::new(format!("{} cannot be changed here", change.name), advice)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"# nix-manager: programs
{ pkgs, ... }:
{
  environment.systemPackages = with pkgs; [
    above

    # Media
    mpv
    # This one is on a second line, and says nothing about a category.
    # off: vlc   # only for old discs

    # Games & more
    kdePackages.kate
    stable.lutris # calm
    (callPackage ./mine.nix { })
  ];

  # Games & more
  programs.steam.enable = true;
  programs.gamemode.enable = false;

  nixpkgs.config.allowUnfreePackages = [ "obsidian" ];
  services.openssh.enable = true; # stays
}
"#;

    fn action(name: &str, action: Action) -> Change {
        Change { list: "programs.nix".into(), name: name.into(), action }
    }

    fn add(name: &str, category: &str) -> Change {
        action(name, Action::Add { category: category.into(), is_on: true, form: Form::default() })
    }

    fn set_up(name: &str, category: &str) -> Change {
        action(name, Action::Add { category: category.into(), is_on: true, form: Form::Module })
    }

    fn to(name: &str, category: &str) -> Change {
        action(name, Action::Move { category: category.into() })
    }

    fn turn(name: &str, form: Form) -> Change {
        action(name, Action::Turn(form))
    }

    /// The lines that went away with a "-", and the lines that are new with a "+".
    fn difference(before: &str, wanted: &Change) -> Vec<String> {
        let after = change(before, wanted).unwrap();
        let only = |left: &str, right: &str, sign: &str| {
            let mut other: Vec<&str> = right.split('\n').collect();
            let mut lines: Vec<&str> = left.split('\n').collect();
            lines.retain(|line| {
                let at = other.iter().position(|one| one == line);
                at.map(|at| other.remove(at)).is_none()
            });
            lines.into_iter().map(|line| format!("{sign}{}", line.trim())).collect::<Vec<_>>()
        };
        [only(before, &after, "-"), only(&after, before, "+")].concat()
    }

    fn title(before: &str, wanted: &Change) -> String {
        change(before, wanted).unwrap_err().title
    }

    /// A list with this in its brackets.
    fn list(inside: &str) -> String {
        format!("{{ pkgs, ... }}:\n{{\n  environment.systemPackages = with pkgs; [{inside}];\n}}\n")
    }

    #[test]
    fn reading() {
        let content = read("programs.nix", LIST).unwrap();
        assert_eq!(content.categories, ["Media", "Games & more"]);
        assert_eq!(content.allowed, BTreeSet::from(["obsidian".to_string()]));
        let entry = |one: &Entry| (one.category.clone(), one.name.clone(), one.is_on, one.form.clone());
        let package = || Form::Package(None);
        let wanted = [
            ("", "above", true, package()),
            ("Media", "mpv", true, package()),
            ("Media", "vlc", false, package()),
            ("Games & more", "kdePackages.kate", true, package()),
            ("Games & more", "lutris", true, Form::Package(Some(Release::Stable))),
            ("Games & more", "steam", true, Form::Module),
            ("Games & more", "gamemode", false, Form::Module),
        ];
        let wanted = wanted.map(|(category, name, is_on, form)| (category.into(), name.into(), is_on, form));
        assert_eq!(content.entries.iter().map(entry).collect::<Vec<_>>(), wanted);
        assert_eq!(read("programs.nix", &empty()).unwrap(), Content::default());
        assert!(is_marked(LIST) && is_marked(&empty()) && !is_marked("{ }\n# nix-manager: programs\n"));
    }

    #[test]
    fn all_ways_to_write_a_list() {
        let names = |text: &str| {
            let entries = read("programs.nix", text).unwrap().entries;
            entries.into_iter().map(|one| one.name).collect::<Vec<_>>().join(" ")
        };
        let ways = [
            "{ pkgs, ... }: { environment.systemPackages = [ pkgs.mpv pkgs.vlc ]; }",
            "{ pkgs, ... }: { environment = { systemPackages = with pkgs; ([ mpv vlc ]); }; }",
            "{ pkgs, ... }: { config.environment.systemPackages = with pkgs; [ mpv vlc ]; }",
            "{ pkgs, ... }: { users.users.ada.packages = with pkgs; [ mpv vlc ]; }",
            "{ pkgs, ... }: { home.packages = with pkgs; [ mpv vlc ]; }",
        ];
        for way in ways {
            assert_eq!(names(way), "mpv vlc");
            let is_of_user = way.contains("ada") || way.contains("home");
            assert_eq!(read("", way).unwrap().is_of_user, is_of_user);
            let after = change(way, &add("sox", "")).unwrap();
            assert_eq!(names(&after), "mpv sox vlc", "{after}");
            assert_eq!(names(&change(&after, &action("vlc", Action::Remove)).unwrap()), "mpv sox");
        }
        let two = "{ pkgs, ... }: { environment.systemPackages = [ ]; home.packages = [ ]; }";
        for text in ["{ }", two, "{ environment.systemPackages = lib.optional true pkgs.mpv; }"] {
            assert_eq!(read("a.nix", text).unwrap_err().title, "a.nix has no plain list of programs");
        }
        let error = read("a.nix", "{\n  a = 1;\n  b = ];\n}\n").unwrap_err();
        assert_eq!((&error.title[..], &error.reason[..]), ("a.nix has a mistake", "Line 3 cannot be read."));
    }

    #[test]
    fn switching() {
        let turn = |name: &str, is_on| difference(LIST, &action(name, Action::Switch(is_on)));
        assert_eq!(turn("mpv", false), ["-mpv", "+# off: mpv"]);
        assert_eq!(turn("vlc", true), ["-# off: vlc   # only for old discs", "+vlc   # only for old discs"]);
        assert_eq!(turn("lutris", false), ["-stable.lutris # calm", "+# off: stable.lutris # calm"]);
        assert_eq!(
            turn("steam", false),
            ["-programs.steam.enable = true;", "+programs.steam.enable = false;"]
        );
        assert!(turn("mpv", true).is_empty() && turn("gamemode", false).is_empty());
        // A line with several of them must not go as a whole.
        let line = list(" mpv vlc sox ");
        let after = change(&line, &action("vlc", Action::Switch(false))).unwrap();
        assert_eq!(after, list("\n    mpv\n    # off: vlc\n    sox\n  "));
        let after = change(&list("\n    mpv vlc\n  "), &action("mpv", Action::Switch(false))).unwrap();
        assert_eq!(after, list("\n    vlc\n    # off: mpv\n  "));
    }

    #[test]
    fn adding_and_removing() {
        assert_eq!(difference(LIST, &add("sox", "Media")), ["+sox"]);
        assert_eq!(difference(LIST, &add("gimp", "Pictures")), ["+# Pictures", "+gimp", "+"]);
        assert_eq!(difference(LIST, &action("lutris", Action::Remove)), ["-stable.lutris # calm"]);
        assert_eq!(difference(LIST, &action("vlc", Action::Remove)), ["-# off: vlc   # only for old discs"]);
        assert_eq!(
            difference(LIST, &add("emacsPackages.\"2048-game\"", "")),
            ["+emacsPackages.\"2048-game\""]
        );
        assert_eq!(difference(LIST, &add("7zz", "")), ["+pkgs.\"7zz\""]);
        assert_eq!(title(LIST, &add("mpv", "")), "mpv is in this list already");
        assert_eq!(title(LIST, &add("a; b", "")), "“a; b” cannot stand in a list");
        assert_eq!(title(LIST, &add("sox", "off: a\n b")), "“off: a\\n b” cannot be a category");
        assert_eq!(title(LIST, &action("sox", Action::Remove)), "sox is not in this list");
        // From nothing, and back to it.
        let first = change(&empty(), &add("mpv", "Media")).unwrap();
        assert!(first.contains("with pkgs; [\n    # Media\n    mpv\n  ];"), "{first}");
        let second = change(&first, &add("lutris", "Games")).unwrap();
        assert!(second.contains("    mpv\n\n    # Games\n    lutris\n  ];"), "{second}");
        assert_eq!(change(&list(" mpv vlc "), &action("mpv", Action::Remove)).unwrap(), list(" vlc "));
    }

    #[test]
    fn modules() {
        assert_eq!(
            difference(LIST, &set_up("gamescope", "Games & more")),
            ["+programs.gamescope.enable = true;"]
        );
        assert_eq!(difference(LIST, &action("steam", Action::Remove)), ["-programs.steam.enable = true;"]);
        // The name of a category goes with the last line below it.
        let first = change(&empty(), &set_up("steam", "Games")).unwrap();
        assert!(first.ends_with("  ];\n\n  # Games\n  programs.steam.enable = true;\n}\n"), "{first}");
        assert_eq!(change(&first, &action("steam", Action::Remove)).unwrap(), empty());
        let second = change(&first, &set_up("wireshark", "Work")).unwrap();
        assert!(second.contains("enable = true;\n\n  # Work\n  programs.wireshark"), "{second}");
        let third = change(&second, &set_up("adb", "")).unwrap();
        assert!(third.contains("  ];\n\n  programs.adb.enable = true;\n\n  # Games\n"), "{third}");
        assert_eq!(change(&third, &to("steam", "Work")).unwrap().matches("  # Games\n").count(), 0);
    }

    #[test]
    fn turning_and_moving() {
        let stable = || Form::Package(Some(Release::Stable));
        assert_eq!(difference(LIST, &turn("mpv", stable())), ["-mpv", "+stable.mpv"]);
        assert_eq!(
            difference(LIST, &turn("lutris", Form::default())),
            ["-stable.lutris # calm", "+lutris # calm"]
        );
        assert_eq!(
            difference(LIST, &turn("steam", Form::default())),
            ["-programs.steam.enable = true;", "+steam"]
        );
        assert!(difference(LIST, &turn("mpv", Form::default())).is_empty());
        let after = change(LIST, &to("lutris", "Media")).unwrap();
        assert!(after.contains("    # Media\n    stable.lutris # calm\n    mpv\n"), "{after}");
        let after = change(LIST, &to("vlc", "Discs")).unwrap();
        assert!(after.contains("\n\n    # Discs\n    # off: vlc # only for old discs\n  ];"), "{after}");
    }

    #[test]
    fn what_a_line_is_about() {
        let lines = ["  mpv # x", "# off: stable.mpv", "pkgs.mpv", "programs.mpv.enable = false;"];
        assert!(lines.iter().all(|line| program_of(line).as_deref() == Some("mpv")));
        assert!(["# mpv", "", "a = 1;", "];"].iter().all(|line| program_of(line).as_deref() != Some("mpv")));
    }

    #[test]
    fn what_stands_at_a_place() {
        let at = |line: usize, column: usize| program_at("programs.nix", LIST, line, column);
        let start = |word: &str| {
            let (line, text) = LIST.lines().enumerate().find(|(_, line)| line.contains(word)).unwrap();
            (line + 1, text.find(word).unwrap() + 1)
        };
        for (word, name) in
            [("mpv", "mpv"), ("kdePackages.kate", "kdePackages.kate"), ("stable.lutris", "lutris")]
        {
            let (line, column) = start(word);
            assert_eq!(at(line, column).as_deref(), Some(name));
            assert_eq!(at(line, column - 1), None);
        }
        let (line, column) = start("vlc");
        assert_eq!((at(line, column), at(0, 0), at(900, 1)), (None, None, None));
    }

    #[test]
    fn licences() {
        assert_eq!(
            difference(LIST, &action("steam", Action::Allow)),
            [
                "-nixpkgs.config.allowUnfreePackages = [ \"obsidian\" ];",
                "+nixpkgs.config.allowUnfreePackages = [ \"obsidian\" \"steam\" ];"
            ]
        );
        assert!(difference(LIST, &action("obsidian", Action::Allow)).is_empty());
        let first = change(&empty(), &action("steam", Action::Allow)).unwrap();
        assert!(first.contains(
            "  ];\n\n  # Not free, but allowed\n  nixpkgs.config.allowUnfreePackages = [ \"steam\" ];\n}"
        ));
        let long = first.replace("[ \"steam\" ]", "[\n    \"steam\"\n  ]");
        assert_eq!(difference(&long, &action("vscode", Action::Allow)), ["+\"vscode\""]);
        // The remark above it is no category of a module.
        let content = read("programs.nix", &change(&first, &set_up("steam", "")).unwrap()).unwrap();
        assert_eq!((content.categories.len(), &content.entries[0].category[..]), (0, ""));
    }

    #[test]
    fn everything_else_stays() {
        let windows = LIST.replace('\n', "\r\n");
        let after = change(&windows, &add("gimp", "Pictures")).unwrap();
        assert_eq!(after.matches('\n').count(), after.matches("\r\n").count());
        assert_eq!(after.replace("\r\n", "\n"), change(LIST, &add("gimp", "Pictures")).unwrap());
        // Every change and the way back.
        for name in ["above", "mpv", "vlc", "kdePackages.kate", "lutris", "steam", "gamemode"] {
            for is_on in [true, false] {
                let after = change(LIST, &action(name, Action::Switch(is_on))).unwrap();
                let was_on = read("", LIST).unwrap().entries.iter().any(|one| one.name == name && one.is_on);
                assert_eq!(change(&after, &action(name, Action::Switch(was_on))).unwrap(), LIST);
            }
        }
    }
}
