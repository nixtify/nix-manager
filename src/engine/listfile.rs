//! The text of one list of programs, such as `packages.toml`. A change touches only the lines of one program. Then the
//! text is read again, and counts only if nothing but this change is different.

use std::{collections::BTreeMap, ops::Range};

use serde::{Deserialize, Serialize};
use toml::{
    Table, Value,
    de::{DeTable, DeValue},
};

use super::explain::Problem;

/// Holds names of packages that are allowed although they are not free. Every other table is a category.
const ALLOWANCE: &str = "allow-unfree";

/// A line for a program.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Empty for a line above all categories.
    pub category: String,
    pub name: String,
    /// `None` for anything that is neither `true` nor `false`.
    pub is_on: Option<bool>,
}

/// What a list says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Content {
    /// The categories in the order of the alphabet, also empty ones.
    pub categories: Vec<String>,
    /// Sorted as in the module for NixOS: if a name is there twice, the first one counts.
    pub entries: Vec<Entry>,
    /// Packages that are not free, and whether they are allowed.
    pub allowed: BTreeMap<String, bool>,
}

/// What should happen to a program in one of the lists.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// The list, as the running system calls it, such as `hosts/desk/packages.toml`.
    pub list: String,
    /// The program, such as `kdePackages.kate`.
    pub name: String,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Action {
    /// A new line. One that is off can switch off what an earlier list has.
    Add {
        category: String,
        is_on: bool,
    },
    Switch(bool),
    Remove,
    Move {
        category: String,
    },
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
            Self::Allow => "allowed, although it is not free".into(),
        }
    }
}

/// Every value with the names that lead to it. This is all that a list means.
type Meaning = BTreeMap<Vec<String>, Value>;

/// The category and the name that a path stands for. `kdePackages.kate = true` and `"kdePackages.kate" = true` mean the
/// same program.
fn split(path: &[String]) -> (&str, String) {
    match path {
        [category, name @ ..] if !name.is_empty() => (category, name.join(".")),
        _ => ("", path.concat()),
    }
}

/// Where a value stands in the text.
struct Spot {
    path: Vec<String>,
    key: Range<usize>,
    value: Range<usize>,
}

impl Spot {
    fn category(&self) -> &str {
        split(&self.path).0
    }

    fn name(&self) -> String {
        split(&self.path).1
    }
}

/// Where everything stands in the text.
#[derive(Default)]
struct Layout {
    spots: Vec<Spot>,
    /// Lines such as `[Media]`.
    headers: Vec<(Vec<String>, Range<usize>)>,
}

impl Layout {
    fn of(text: &str) -> Result<Self, toml::de::Error> {
        let mut layout = Self::default();
        layout.look_into(text, DeTable::parse(text)?.get_ref(), &[]);
        Ok(layout)
    }

    fn look_into(&mut self, text: &str, table: &DeTable, above: &[String]) {
        for (key, value) in table {
            let path = [above, &[key.get_ref().to_string()]].concat();
            let DeValue::Table(inner) = value.get_ref() else {
                self.spots.push(Spot { path, key: key.span(), value: value.span() });
                continue;
            };
            self.look_into(text, inner, &path);
            // Tables without a header stand between braces, or only exist because of a name with a dot.
            if text.get(value.span()).is_some_and(|start| start.starts_with('[')) {
                self.headers.push((path, value.span()));
            }
        }
    }

    /// The lines right below a header, in the order of the text.
    fn below(&self, header: &Range<usize>) -> Vec<&Spot> {
        let next = self.headers.iter().map(|(_, other)| other.start).filter(|start| *start > header.start);
        let section = header.end..next.min().unwrap_or(usize::MAX);
        let mut spots: Vec<&Spot> =
            self.spots.iter().filter(|spot| section.contains(&spot.key.start)).collect();
        spots.sort_by_key(|spot| spot.key.start);
        spots
    }
}

fn collect(table: Table, above: &[String], meaning: &mut Meaning) {
    for (key, value) in table {
        let path = [above, &[key]].concat();
        match value {
            Value::Table(inner) => collect(inner, &path, meaning),
            value => drop(meaning.insert(path, value)),
        }
    }
}

fn meaning(text: &str) -> Result<Meaning, toml::de::Error> {
    let mut meaning = Meaning::new();
    collect(toml::from_str(text)?, &[], &mut meaning);
    Ok(meaning)
}

/// Reads a text like Nix does.
fn parse(list: &str, text: &str) -> Result<Table, Problem> {
    let table = DeTable::parse(text).map_err(|error| {
        let start = error.span().map_or(0, |span| span.start);
        mistake(list, text, start, error.message().trim_end_matches('.'))
    })?;
    let allowance = table.get_ref().get(ALLOWANCE).filter(|value| !value.get_ref().is_table());
    let mistaken =
        allowance.map(|value| (value.span().start, "“allow-unfree” has to be a table with packages"));
    let place = table.span();
    match refused(text, &DeValue::Table(table.into_inner()), place).or(mistaken) {
        Some((start, why)) => Err(mistake(list, text, start, why)),
        None => toml::from_str(text).map_err(|error| mistake(list, text, 0, error.message())),
    }
}

/// The first thing in a value that newer versions of TOML allow, but not the one that Nix knows: where, and why.
fn refused(text: &str, value: &DeValue, place: Range<usize>) -> Option<(usize, &'static str)> {
    let raw = text.get(place.clone()).unwrap_or_default();
    let here = |why| Some((place.start, why));
    let letters = |place: Range<usize>, value: &str| {
        let raw = text.get(place.clone()).unwrap_or_default().replace(r"\\", "");
        let is_strange = raw.starts_with('"') && (raw.contains(r"\e") || raw.contains(r"\x"));
        let why = "Nix does not know “\\e”, “\\x” and “\\u0000”";
        (is_strange || value.contains('\0')).then_some((place.start, why))
    };
    match value {
        DeValue::Datetime(_) => here("Nix does not know dates and times"),
        DeValue::String(value) => letters(place, value),
        DeValue::Array(items) => {
            items.iter().filter_map(|item| refused(text, item.get_ref(), item.span())).min()
        }
        DeValue::Table(table) => {
            // Only a value can go over several lines.
            let is_long =
                raw.contains('\n') && !["[", "\"\"\"", "'''"].iter().any(|start| raw.contains(start));
            let has_comma = raw.trim_end_matches('}').trim_end().ends_with(',');
            if raw.starts_with('{') && (is_long || has_comma) {
                return here("everything between { and } has to be in one line, without a comma at the end");
            }
            let all = table.iter().flat_map(|(name, value)| {
                [letters(name.span(), name.get_ref()), refused(text, value.get_ref(), value.span())]
            });
            all.flatten().min()
        }
        _ => None,
    }
}

pub fn read(list: &str, text: &str) -> Result<Content, Problem> {
    let table = parse(list, text)?;
    let is_category = |(name, value): &(&String, &Value)| value.is_table() && *name != ALLOWANCE;
    let mut content = Content {
        categories: table.iter().filter(is_category).map(|(name, _)| name.clone()).collect(),
        ..Content::default()
    };
    let mut meaning = Meaning::new();
    collect(table, &[], &mut meaning);
    for (path, value) in meaning {
        let (category, name) = split(&path);
        let is_on = value.as_bool();
        if category == ALLOWANCE {
            content.allowed.insert(name, is_on == Some(true));
        } else {
            content.entries.push(Entry { category: category.into(), name, is_on });
        }
    }
    Ok(content)
}

fn mistake(list: &str, text: &str, start: usize, why: &str) -> Problem {
    let number = text.bytes().take(start).filter(|byte| *byte == b'\n').count();
    Problem::new(format!("{list} has a mistake"), "Correct the file, then try again.")
        .because(format!("Line {} cannot be read: {why}.", number + 1))
        .showing(text.lines().nth(number).unwrap_or_default().trim())
        .after_change()
}

/// The text with one change. Everything that has nothing to do with it stays letter by letter.
pub fn change(text: &str, change: &Change) -> Result<String, Problem> {
    let mut wanted = Meaning::new();
    collect(parse(&change.list, text)?, &[], &mut wanted);
    let mut draft = Draft { text: text.to_string(), wanted };
    match &change.action {
        Action::Add { category, is_on } => {
            let name = plain_name(&change.name).ok_or_else(|| no_name(&change.name))?;
            let category = plain_category(category).ok_or_else(|| no_category(category))?;
            if !draft.spots(&name).is_empty() {
                let advice = format!("Look for it in {}, and switch it on there.", change.list);
                return Err(Problem::new(format!("{name} is in this list already"), advice));
            }
            draft.insert(category, &line(name, Value::Boolean(*is_on)));
        }
        Action::Switch(is_on) => draft.meant(change)?.iter().for_each(|spot| draft.switch(spot, *is_on)),
        Action::Remove => draft.remove(&draft.meant(change)?),
        Action::Move { category } => {
            let category = plain_category(category).ok_or_else(|| no_category(category))?;
            let spots = draft.meant(change)?;
            if spots.iter().any(|spot| spot.category() != category) {
                let line = spots.iter().min_by_key(|spot| &spot.path).map(|spot| draft.line(spot));
                draft.remove(&spots);
                draft.insert(category, &line.unwrap_or_default());
            }
        }
        Action::Allow => {
            let name = plain_name(&change.name).ok_or_else(|| no_name(&change.name))?;
            match draft.find(|spot| spot.category() == ALLOWANCE && spot.name() == name).first() {
                Some(spot) => draft.switch(spot, true),
                None => draft.insert(ALLOWANCE, &line(name, Value::Boolean(true))),
            }
        }
    }
    if meaning(&draft.text).ok().as_ref() == Some(&draft.wanted) {
        Ok(draft.text)
    } else {
        Err(refusal(change))
    }
}

/// A text while it is changed, and next to it what it has to mean afterwards. Nothing in here has to be careful with
/// strange forms, because the two are compared in the end.
struct Draft {
    text: String,
    wanted: Meaning,
}

impl Draft {
    fn layout(&self) -> Layout {
        Layout::of(&self.text).unwrap_or_default()
    }

    /// From the end of the text to its start, so that a change does not move the others.
    fn find(&self, is_meant: impl Fn(&Spot) -> bool) -> Vec<Spot> {
        let mut spots: Vec<Spot> = self.layout().spots.into_iter().filter(is_meant).collect();
        spots.sort_by_key(|spot| std::cmp::Reverse(spot.key.start));
        spots
    }

    fn spots(&self, name: &str) -> Vec<Spot> {
        self.find(|spot| spot.category() != ALLOWANCE && spot.name() == name)
    }

    /// All lines for the program that is meant. More than one is a mistake, and the change is for all of them.
    fn meant(&self, change: &Change) -> Result<Vec<Spot>, Problem> {
        let spots = self.spots(&change.name);
        if spots.is_empty() {
            let advice = format!("Somebody has changed {} in the meantime.", change.list);
            return Err(Problem::new(format!("{} is not in this list", change.name), advice));
        }
        Ok(spots)
    }

    fn switch(&mut self, spot: &Spot, is_on: bool) {
        self.text.replace_range(spot.value.clone(), &is_on.to_string());
        self.wanted.insert(spot.path.clone(), Value::Boolean(is_on));
    }

    fn whole_line(&self, spot: &Spot) -> Range<usize> {
        let start = self.text[..spot.key.start].rfind('\n').map_or(0, |at| at + 1);
        start..self.line_end(spot.value.end)
    }

    fn line_end(&self, from: usize) -> usize {
        self.text[from..].find('\n').map_or(self.text.len(), |at| from + at + 1)
    }

    fn remove(&mut self, spots: &[Spot]) {
        let lines: Vec<Range<usize>> = spots.iter().map(|spot| self.whole_line(spot)).collect();
        let mut rest = self.text.len();
        for line in lines {
            // Two of them can share a line.
            let line = line.start.min(rest)..line.end.min(rest);
            rest = line.start;
            self.text.replace_range(line, "");
        }
        self.wanted.retain(|path, _| spots.iter().all(|spot| spot.path != *path));
    }

    /// The line of a program for another place, with its comment if possible. Below `[Media.kdePackages]` a line does
    /// not hold the whole name.
    fn line(&self, spot: &Spot) -> String {
        let old = self.text[self.whole_line(spot)].trim();
        let has_name = |meaning: Meaning| meaning.into_keys().map(|path| path.join(".")).eq([spot.name()]);
        if meaning(old).is_ok_and(has_name) {
            return old.to_string();
        }
        line(spot.name(), self.wanted.get(&spot.path).cloned().unwrap_or(Value::Boolean(false)))
    }

    /// Puts a line into its category, in alphabetical order if the others have one. A new category goes to the end.
    fn insert(&mut self, category: &str, line: &str) {
        let end = if self.text.contains("\r\n") { "\r\n" } else { "\n" };
        let new = meaning(line).unwrap_or_default();
        let name = new.keys().map(|path| path.join(".")).next().unwrap_or_default();
        let (place, header) = match self.place_in(category, &name) {
            Some(place) => (place, String::new()),
            None => {
                let has_space = self.text.trim().is_empty() || self.text.ends_with(&end.repeat(2));
                (self.text.len(), format!("{}{}{end}", if has_space { "" } else { end }, header(category)))
            }
        };
        let is_new_line = place == 0 || self.text[..place].ends_with('\n');
        let gap = if is_new_line { "" } else { end };
        self.text.insert_str(place, &format!("{gap}{header}{line}{end}"));
        let inside = |(path, value)| ([vec![category.to_string()], path].concat(), value);
        self.wanted.extend(new.into_iter().map(inside));
    }

    /// Where a new line belongs: behind the last line that comes before it, so that comments stay with what is below
    /// them.
    fn place_in(&self, category: &str, name: &str) -> Option<usize> {
        let layout = self.layout();
        let (_, header) = layout.headers.iter().find(|(path, _)| path[..] == [category])?;
        let is_before = |spot: &&&Spot| spot.name().to_lowercase() < name.to_lowercase();
        let last = layout.below(header).iter().take_while(is_before).last().map(|spot| spot.value.end);
        Some(self.line_end(last.unwrap_or(header.end)))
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

fn plain_category(category: &str) -> Option<&str> {
    let category = category.trim();
    let is_usable = !category.is_empty() && category != ALLOWANCE && !category.contains(char::is_control);
    is_usable.then_some(category)
}

/// A line for a list. What needs quotes gets them.
fn line(name: String, value: Value) -> String {
    toml::to_string(&Table::from_iter([(name, value)])).unwrap_or_default().trim_end().to_string()
}

fn header(category: &str) -> String {
    line(category.to_string(), Value::Table(Table::new()))
}

fn no_name(name: &str) -> Problem {
    Problem::new(
        format!("“{}” cannot stand in a list", name.escape_debug()),
        "Only names of packages can, such as kdePackages.kate.",
    )
}

fn no_category(category: &str) -> Problem {
    let title = format!("“{}” cannot be a category", category.escape_debug());
    Problem::new(title, "Choose a name in one line, such as Media.")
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

    const LIST: &str = r#"# Programs for this computer.
above = true

[Media]
# players
mpv = true
vlc = false   # only for old discs

["Games & more"]
"kdePackages.kate" = true
kdePackages.okular = true

[allow-unfree]
obsidian = true
"#;

    fn action(name: &str, action: Action) -> Change {
        Change { list: "packages.toml".into(), name: name.into(), action }
    }

    fn add(name: &str, category: &str) -> Change {
        action(name, Action::Add { category: category.into(), is_on: true })
    }

    fn to(name: &str, category: &str) -> Change {
        action(name, Action::Move { category: category.into() })
    }

    /// The lines that went away and the lines that are new.
    fn difference(before: &str, wanted: &Change) -> (Vec<String>, Vec<String>) {
        let after = change(before, wanted).unwrap();
        let only = |left: &str, right: &str| {
            let mut other: Vec<&str> = right.split('\n').collect();
            let mut lines: Vec<&str> = left.split('\n').collect();
            lines.retain(|line| match other.iter().position(|one| one == line) {
                Some(at) => {
                    other.remove(at);
                    false
                }
                None => true,
            });
            lines.into_iter().map(str::to_string).collect()
        };
        (only(before, &after), only(&after, before))
    }

    fn title(before: &str, wanted: &Change) -> String {
        change(before, wanted).unwrap_err().title
    }

    #[test]
    fn reading() {
        let content = read("packages.toml", LIST).unwrap();
        assert_eq!(content.categories, ["Games & more", "Media"]);
        assert_eq!(content.allowed, BTreeMap::from([("obsidian".to_string(), true)]));
        let entries: Vec<_> =
            content.entries.iter().map(|one| (&one.category[..], &one.name[..], one.is_on)).collect();
        let wanted = [
            ("Games & more", "kdePackages.okular", Some(true)),
            ("Games & more", "kdePackages.kate", Some(true)),
            ("Media", "mpv", Some(true)),
            ("Media", "vlc", Some(false)),
            ("", "above", Some(true)),
        ];
        assert_eq!(entries, wanted);
    }

    #[test]
    fn one_line_at_a_time() {
        let lines = |list: &[&str]| list.iter().map(|line| line.to_string()).collect::<Vec<_>>();
        for (wanted, old, new) in [
            (add("loupe", "Media"), lines(&[]), lines(&["loupe = true"])),
            (add("kdePackages.ark", "Media"), lines(&[]), lines(&["\"kdePackages.ark\" = true"])),
            (add("emacsPackages.\"0x0\"", "Media"), lines(&[]), lines(&["\"emacsPackages.0x0\" = true"])),
            (add("obsidian", "Work"), lines(&[]), lines(&["[Work]", "obsidian = true", ""])),
            (action("above", Action::Switch(false)), lines(&["above = true"]), lines(&["above = false"])),
            (
                action("vlc", Action::Switch(true)),
                lines(&["vlc = false   # only for old discs"]),
                lines(&["vlc = true   # only for old discs"]),
            ),
            (action("mpv", Action::Remove), lines(&["mpv = true"]), lines(&[])),
            (action("kdePackages.okular", Action::Remove), lines(&["kdePackages.okular = true"]), lines(&[])),
            (action("steam-unwrapped", Action::Allow), lines(&[]), lines(&["steam-unwrapped = true"])),
            (action("obsidian", Action::Allow), lines(&[]), lines(&[])),
            (to("mpv", "Media"), lines(&[]), lines(&[])),
        ] {
            assert_eq!(difference(LIST, &wanted), (old, new), "{wanted:?}");
        }
    }

    #[test]
    fn new_lines_are_sorted() {
        let list = "[Media]\n# players\nmpv = true\n\n# discs\nVLC = true\n[Work]\n";
        for (name, wanted) in [
            ("loupe", list.replace("[Media]\n", "[Media]\nloupe = true\n")),
            ("sox", list.replace("mpv = true\n", "mpv = true\nsox = true\n")),
            ("yt-dlp", list.replace("VLC = true\n", "VLC = true\nyt-dlp = true\n")),
        ] {
            assert_eq!(change(list, &add(name, "Media")).unwrap(), wanted);
        }
        assert_eq!(change(list, &add("a", "Work")).unwrap(), format!("{list}a = true\n"));
    }

    #[test]
    fn a_line_moves_with_its_comment() {
        let moved = change(LIST, &to("vlc", "Work")).unwrap();
        assert!(moved.ends_with("\n\n[Work]\nvlc = false   # only for old discs\n"));
        assert!(!moved.contains("mpv = true\nvlc"));
        // Here the line does not hold the whole name.
        let list = "[Media.kdePackages]\nkate = true # text\n[Work]\n";
        assert_eq!(
            change(list, &to("kdePackages.kate", "Work")).unwrap(),
            "[Media.kdePackages]\n[Work]\n\"kdePackages.kate\" = true\n"
        );
    }

    #[test]
    fn any_kind_of_file() {
        assert_eq!(change("", &add("mpv", "Media")).unwrap(), "[Media]\nmpv = true\n");
        assert_eq!(
            change("# only this", &add("mpv", "a.b")).unwrap(),
            "# only this\n\n[\"a.b\"]\nmpv = true\n"
        );
        assert_eq!(
            change("[Media]\nmpv = true", &add("vlc", "Media")).unwrap(),
            "[Media]\nmpv = true\nvlc = true\n"
        );
        assert_eq!(change("[Media]\nmpv = true", &action("mpv", Action::Remove)).unwrap(), "[Media]\n");
        let windows = "[Media]\r\nmpv = true\r\n";
        assert_eq!(change(windows, &add("vlc", "Media")).unwrap(), format!("{windows}vlc = true\r\n"));
        assert_eq!(
            change(windows, &add("vlc", "Work")).unwrap(),
            format!("{windows}\r\n[Work]\r\nvlc = true\r\n")
        );
        let marked = "\u{feff}[Media]\nmpv = true\n";
        assert_eq!(change(marked, &add("vlc", "Media")).unwrap(), format!("{marked}vlc = true\n"));
    }

    #[test]
    fn a_text_that_looks_like_a_list_stays() {
        let list = "[Media]\nnote = \"\"\"\n[Work]\nmpv = true\n\"\"\"\n[Work]\nmpv = true\n";
        let removed = change(list, &action("mpv", Action::Remove)).unwrap();
        assert_eq!(removed, list.strip_suffix("mpv = true\n").unwrap());
        assert_eq!(change(list, &add("vlc", "Work")).unwrap(), format!("{list}vlc = true\n"));
    }

    #[test]
    fn twice_in_one_list() {
        let list = "[A]\nmpv = false\nx = true\n[B]\nmpv = true\n\"mpv\\u0041\" = true\n";
        assert_eq!(read("", list).unwrap().entries[0].is_on, Some(false));
        let off = change(list, &action("mpv", Action::Switch(true))).unwrap();
        assert_eq!(off, list.replace("mpv = false", "mpv = true"));
        let removed = change(list, &action("mpv", Action::Remove)).unwrap();
        assert_eq!(removed, "[A]\nx = true\n[B]\n\"mpv\\u0041\" = true\n");
        let moved = change(list, &to("mpv", "B")).unwrap();
        assert_eq!(moved, "[A]\nx = true\n[B]\nmpv = false\n\"mpv\\u0041\" = true\n");
    }

    #[test]
    fn strange_forms_are_refused() {
        let off = action("mpv", Action::Switch(false));
        let gone = action("mpv", Action::Remove);
        let several = "Media = { mpv = true, vlc = true }\n";
        assert_eq!(change(several, &off).unwrap(), "Media = { mpv = false, vlc = true }\n");
        assert_eq!(title(several, &gone), "mpv cannot be changed here");
        let shared = "Media = { \"mpv.x\" = true, mpv.x = true, sox = true }\n[Work]\n";
        assert_eq!(title(shared, &action("mpv.x", Action::Remove)), "mpv.x cannot be changed here");
        assert_eq!(title(shared, &to("mpv.x", "Work")), "mpv.x cannot be changed here");
        assert_eq!(title(several, &add("sox", "Media")), "sox cannot be changed here");
        assert_eq!(title("Media.mpv = true\n", &add("sox", "Media")), "sox cannot be changed here");
        assert_eq!(title("[[Media]]\nmpv = true\n", &add("sox", "Media")), "sox cannot be changed here");
        assert_eq!(title("[Media]\nvlc = true\n", &off), "mpv is not in this list");
        assert_eq!(title(LIST, &add("mpv", "Work")), "mpv is in this list already");
        assert_eq!(title("[Media]\nmpv = { on = true }\n", &off), "mpv is not in this list");
        // A strange value can be put right.
        assert_eq!(change("[Media]\nmpv = \"yes\"\n", &off).unwrap(), "[Media]\nmpv = false\n");
    }

    #[test]
    fn names_are_only_names() {
        for name in [
            "",
            ".",
            "a..b",
            "a b",
            "a\nb = true",
            "../x",
            "a\" = true #",
            "${x}",
            "zigPackages.\"0.14\"",
            "ü",
        ] {
            assert!(title(LIST, &add(name, "Media")).ends_with("cannot stand in a list"), "{name}");
        }
        for category in ["", "  ", "a\nb", "allow-unfree"] {
            assert!(title(LIST, &add("sox", category)).ends_with("cannot be a category"), "{category}");
        }
        for category in ["it's", "say \"hi\"", "a\\b", "]", "# no", "Spiele & Büro", "[[x]]"] {
            let content = read("", &change(LIST, &add("sox", category)).unwrap()).unwrap();
            assert!(content.categories.contains(&category.to_string()), "{category}");
        }
    }

    #[test]
    fn a_mistake_says_where_it_is() {
        let text = "[Media]\nmpv = true\nvlc = tru\n";
        let problem = read("packages.toml", text).unwrap_err();
        assert_eq!(problem.title, "packages.toml has a mistake");
        assert_eq!(problem.reason, "Line 3 cannot be read: invalid boolean, expected `true`.");
        assert_eq!(problem.excerpt, "vlc = tru");
        assert_eq!(change(text, &add("sox", "Media")).unwrap_err(), problem);
        assert!(read("", "[Media]\nmpv = true\nmpv = false\n").is_err());
    }

    /// Nix 2.34 reads TOML 1.0, and this program 1.1.
    #[test]
    fn what_nix_refuses_is_a_mistake() {
        let dates = "Line 2 cannot be read: Nix does not know dates and times.";
        let line = "Line 1 cannot be read: everything between { and } has to be in one line, without a comma at the end.";
        let letters = "Line 1 cannot be read: Nix does not know “\\e”, “\\x” and “\\u0000”.";
        for (text, reason) in [
            ("[Media]\nmpv = 2026-12-26\nvlc = 10:30:00\n", dates),
            ("[Media]\nmpv = [true, 10:30:00]\n", dates),
            ("Media = { \"mpv\" = true,\n vlc = true }\n", line),
            ("Media = { mpv = true, }\n", line),
            ("\"mpv\\e\" = true\n", letters),
            ("[\"Media\\x41\"]\nmpv = true\n", letters),
            ("mpv = \"\\u0000\"\n", letters),
            (
                "allow-unfree = true\n[Media]\nmpv = true\n",
                "Line 1 cannot be read: “allow-unfree” has to be a table with packages.",
            ),
        ] {
            let problem = read("packages.toml", text).unwrap_err();
            assert_eq!(problem.reason, reason, "{text}");
            assert_eq!(change(text, &add("sox", "Media")).unwrap_err().reason, reason, "{text}");
        }
        for text in [
            "Media = { mpv = true, vlc = [\n1,\n] }\n",
            "Media = { mpv = \"\"\"\n\"\"\" }\n",
            "\"mpv\\\\e\" = '\\x'\n",
            "\u{feff}[Media]\r\nmpv = 1.5\r\n",
        ] {
            assert!(read("", text).is_ok(), "{text}");
        }
    }

    #[test]
    fn long_lists() {
        let lines = (0..10_000).map(|number| format!("package-{number:05} = true\n"));
        let list = format!("[All]\n{}", lines.collect::<String>());
        let start = std::time::Instant::now();
        let after = change(&list, &add("package-05000a", "All")).unwrap();
        assert!(after.contains("package-05000 = true\npackage-05000a = true\npackage-05001 = true\n"));
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }
}
