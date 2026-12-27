//! Finds a known text in what a program says, and tells it in other words. The texts are in `reasons.rs`.

use std::collections::BTreeMap;

use super::{
    explain::{Again, Problem},
    known::{self, Known},
};

/// Longer lines stay as they are, because nobody writes a message like that.
const LONGEST: usize = 20_000;

/// Something that can go wrong: how to notice it, and what to say about it.
pub struct Rule {
    /// It fits if one of these texts is there. `{name}` stands for anything up to what comes next in the same line,
    /// `{name*}` can go over several lines, and `{*}` is the same without a name. The second `{name}` has to be equal
    /// to the first.
    when: &'static [&'static str],
    /// Something that has to be anywhere in all that was said.
    with: &'static str,
    only_if: fn(&Facts, &Known) -> bool,
    title: &'static str,
    reason: &'static str,
    advice: &'static str,
    again: Again,
    shows: Shows,
    /// Whether it comes from nixpkgs, whatever the message names.
    pub is_nixpkgs: bool,
    /// Whether no package is to blame, but the computer or its connection.
    pub is_outside: bool,
}

/// Which lines go below the explanation.
#[derive(Clone, Copy, PartialEq)]
enum Shows {
    /// What the message says after its first line.
    Rest,
    /// Only the lines that the rule was found by.
    Match,
    Nothing,
}

/// A rule for these texts. A title that needs something nobody knows makes room for the next rule.
pub const fn when(texts: &'static [&'static str], title: &'static str) -> Rule {
    Rule {
        when: texts,
        with: "",
        only_if: |_, _| true,
        title,
        reason: "",
        advice: "",
        again: Again::Helps,
        shows: Shows::Rest,
        is_nixpkgs: false,
        is_outside: false,
    }
}

impl Rule {
    pub const fn because(mut self, reason: &'static str) -> Self {
        self.reason = reason;
        self
    }

    pub const fn advice(mut self, advice: &'static str) -> Self {
        self.advice = advice;
        self
    }

    pub const fn with(mut self, text: &'static str) -> Self {
        self.with = text;
        self
    }

    pub const fn only_if(mut self, fits: fn(&Facts, &Known) -> bool) -> Self {
        self.only_if = fits;
        self
    }

    /// Nothing gets better before somebody has changed something.
    pub const fn after_change(mut self) -> Self {
        self.again = Again::AfterChange;
        self
    }

    pub const fn shows_match(mut self) -> Self {
        self.shows = Shows::Match;
        self
    }

    pub const fn shows_nothing(mut self) -> Self {
        self.shows = Shows::Nothing;
        self
    }

    pub const fn blames_nixpkgs(mut self) -> Self {
        self.is_nixpkgs = true;
        self
    }

    pub const fn blames_no_package(mut self) -> Self {
        self.is_outside = true;
        self
    }

    /// Whether what goes below the explanation is not named here.
    pub fn shows_rest(&self) -> bool {
        self.shows == Shows::Rest
    }

    /// What it says about a text. `all` is everything that was said, and `facts` is what is known already.
    pub fn tell(&self, text: &str, all: &str, facts: &Facts, known: &Known) -> Option<Problem> {
        let flat = flat(text);
        self.when.iter().find_map(|pattern| {
            let mut facts = facts.clone();
            if !self.with.is_empty() {
                find(self.with, all, &mut facts)?;
            }
            let (start, end) = find(pattern, &flat, &mut facts)?;
            facts.conclude(known);
            if !(self.only_if)(&facts, known) {
                return None;
            }
            let fill = |text: &str| fill(text, &facts, known);
            let excerpt = match self.shows {
                Shows::Rest => rest(text),
                Shows::Match => {
                    let start = flat[..start].rfind('\n').map_or(0, |at| at + 1);
                    let end = flat[..end].trim_end().len();
                    let end = flat[end..].find('\n').map_or(flat.len(), |length| end + length);
                    flat[start..end].to_string()
                }
                Shows::Nothing => String::new(),
            };
            Some(Problem {
                title: fill(self.title)?,
                reason: fill(self.reason)?,
                advice: fill(self.advice)?.into(),
                excerpt: known.text(&excerpt).into(),
                again: self.again,
                source: facts.get("input").map(Into::into),
                ..Problem::default()
            })
        })
    }
}

/// The first of these rules that fits.
pub fn first<'a>(
    rules: &'a [Rule],
    text: &str,
    all: &str,
    facts: &Facts,
    known: &Known,
) -> Option<(&'a Rule, Problem)> {
    rules.iter().find_map(|rule| Some((rule, rule.tell(text, all, facts, known)?)))
}

/// What a message names, each under the name that the pattern gives it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts(BTreeMap<String, String>);

impl Facts {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    pub fn set(&mut self, name: &str, value: impl Into<String>) {
        self.0.insert(name.into(), value.into());
    }

    /// Adds what follows from the rest.
    fn conclude(&mut self, known: &Known) {
        let list = |text: &str| -> Vec<String> {
            let names = text.trim_matches(['{', '}']).split(", ").filter(|name| !name.is_empty());
            names.map(str::to_string).collect()
        };
        if let (Some(needed), Some(offered)) = (self.get("needed"), self.get("offered")) {
            let offered = list(offered);
            let missing: Vec<String> =
                list(needed).into_iter().filter(|name| !offered.contains(name)).collect();
            self.set("missing", missing.join(", "));
        }
        // Nix also names the parts of a list, but nobody gave them a name.
        if let Some((option, _)) = self.get("option").and_then(|option| option.split_once(".\"[definition "))
        {
            let option = option.to_string();
            self.set("option", option);
        }
        for (file, line) in [("file", "at"), ("other", "at other")] {
            if let (Some(path), Some(option)) = (self.get(file), self.get("option")) {
                let number = known.line_of(path, option).map(|line| format!(":{line}")).unwrap_or_default();
                self.set(line, known.file(path) + &number);
            }
        }
    }
}

/// A message without its indentation and its empty lines, which are different everywhere.
pub fn flat(text: &str) -> String {
    text.lines().map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
}

/// Everything after the first line that says something, without the indentation.
pub fn rest(text: &str) -> String {
    let is_empty = |line: &&str| line.trim().is_empty();
    let lines: Vec<&str> = text.lines().skip_while(is_empty).skip(1).skip_while(is_empty).collect();
    let indentation = |line: &&&str| line.len() - line.trim_start().len();
    let least = lines.iter().filter(|line| !line.trim().is_empty()).map(|line| indentation(&line)).min();
    let least = least.unwrap_or(0);
    let lines = lines.iter().map(|line| line.get(least..).unwrap_or_default()).take(12);
    lines.collect::<Vec<_>>().join("\n").trim_end().to_string()
}

enum Piece<'a> {
    Text(&'a str),
    Hole { name: &'a str, is_long: bool },
}

fn pieces(pattern: &str) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    let mut rest = pattern;
    while let Some((text, after)) = rest.split_once('{') {
        let Some((name, after)) = after.split_once('}') else { break };
        if !text.is_empty() {
            pieces.push(Piece::Text(text));
        }
        pieces.push(Piece::Hole { name: name.trim_end_matches('*'), is_long: name.ends_with('*') });
        rest = after;
    }
    if !rest.is_empty() {
        pieces.push(Piece::Text(rest));
    }
    pieces
}

/// Looks for a pattern, and writes down what is in its holes. The answer is where it begins and ends.
pub fn find(pattern: &str, text: &str, facts: &mut Facts) -> Option<(usize, usize)> {
    let pieces = pieces(pattern);
    let starts: Vec<usize> = match pieces.first()? {
        Piece::Text(first) => text.match_indices(first).map(|(at, _)| at).collect(),
        Piece::Hole { .. } => [0].into_iter().chain(text.match_indices('\n').map(|(at, _)| at + 1)).collect(),
    };
    starts.into_iter().find_map(|start| {
        let mut found = facts.clone();
        let end = fit(&pieces, text, start, &mut found)?;
        *facts = found;
        Some((start, end))
    })
}

pub fn fits(pattern: &str, text: &str) -> bool {
    find(pattern, text, &mut Facts::default()).is_some()
}

/// What is in the hole of a pattern that has only one with a name.
pub fn value(pattern: &str, text: &str) -> Option<String> {
    let mut facts = Facts::default();
    find(pattern, text, &mut facts)?;
    facts.0.into_values().next()
}

fn fit(pieces: &[Piece], text: &str, at: usize, facts: &mut Facts) -> Option<usize> {
    let (name, is_long, rest) = match pieces {
        [] => return Some(at),
        [Piece::Text(piece), rest @ ..] => {
            return text[at..].starts_with(piece).then(|| fit(rest, text, at + piece.len(), facts))?;
        }
        [Piece::Hole { name, is_long }, rest @ ..] => (*name, *is_long, rest),
    };
    let line = text[at..].find('\n').map_or(text.len(), |length| at + length);
    let limit = if is_long { text.len() } else { line }.min(at + LONGEST);
    let mut fill = |end: usize| {
        let value = text[at..end].trim();
        if !name.is_empty() && facts.get(name).is_some_and(|known| known != value) {
            return None;
        }
        let mut found = facts.clone();
        if !name.is_empty() && !value.is_empty() {
            found.set(name, value);
        }
        let end = fit(rest, text, end, &mut found)?;
        *facts = found;
        Some(end)
    };
    match rest.first() {
        Some(Piece::Text(next)) => {
            let ends = text[at..].match_indices(next).map(|(length, _)| at + length);
            ends.take_while(|end| *end <= limit).find_map(fill)
        }
        _ if text.is_char_boundary(limit) => fill(limit),
        _ => None,
    }
}

/// Puts facts into a text: `{path:package}` is the fact `path` as the name of a package. Without the fact, there is no
/// text.
fn fill(text: &str, facts: &Facts, known: &Known) -> Option<String> {
    let mut filled = String::new();
    for piece in pieces(text) {
        filled += &match piece {
            Piece::Text(text) => text.to_string(),
            Piece::Hole { name, .. } => {
                let (name, form) = name.split_once(':').unwrap_or((name, ""));
                let value = facts.get(name)?;
                match form {
                    "package" => known::package(value),
                    "inside" => known::inside_package(value).into(),
                    "file" => known.file(value),
                    "place" => known.place(value),
                    "server" => known::host(value).into(),
                    "computers" => known::processor(value),
                    "time" => known::time(value),
                    "sentence" => known::sentence(&known.text(&value.replace('\n', " "))),
                    // Only the first point of a list, or all of them.
                    "first" => {
                        let first = value.split("\n- ").next().unwrap_or(value);
                        known::ended(&known.text(&first.replace('\n', " ")))
                    }
                    "list" => known::ended(&value.trim_start_matches("- ").replace("\n- ", ", ")),
                    "words" => value.replace(['`', '\''], ""),
                    "kind" => known::kind(value),
                    "short" => crate::util::shorten(value, 80).into_owned(),
                    "capital" => known::capital(value),
                    _ => value.into(),
                }
            }
        };
    }
    Some(filled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(pattern: &str, text: &str) -> Option<Vec<(String, String)>> {
        let mut facts = Facts::default();
        find(pattern, text, &mut facts)?;
        Some(facts.0.into_iter().collect())
    }

    #[test]
    fn holes_take_what_is_between() {
        let pair = |name: &str, value: &str| (name.to_string(), value.to_string());
        let text = "one\nThe option `a.b' is not of type `x'y'. Values:\n- In `f': 1\n- In `g': 2";
        let option = "The option `{option}' is not of type `{type}'. Values:\n- In `{file}': {value}";
        assert_eq!(
            found(option, text),
            Some(vec![pair("file", "f"), pair("option", "a.b"), pair("type", "x'y"), pair("value", "1")])
        );
        // One line only, unless it says something else.
        assert_eq!(found("one{rest}type", text), None);
        assert_eq!(found("one{*}- In `{last}': 2", text), Some(vec![pair("last", "g")]));
        assert_eq!(found("{line}: 1", text), Some(vec![pair("line", "- In `f'")]));
        // What has the same name is the same.
        assert_eq!(found("a '{x}' and a '{x}'", "a 'b' and a 'c'"), None);
        assert!(found("a '{x}' and a '{x}'", "a 'b' and a 'b'").is_some());
        // What is empty is not known.
        assert_eq!(found("In `g':{value}", "In `g':"), Some(Vec::new()));
    }

    #[test]
    fn a_rule_says_only_what_it_knows() {
        const RULES: [Rule; 2] = [
            when(&["cannot read '{path}'"], "{path:file} has a problem in {input}").after_change(),
            when(&["cannot read '{path}'"], "{path:file} has a problem"),
        ];
        let known = Known { folder: "/home/demo/nix".into(), ..Known::default() };
        let tell = |facts: &Facts| {
            first(&RULES, "error: cannot read '/home/demo/nix/a.nix'\n     x\n       y", "", facts, &known)
        };
        let mut facts = Facts::default();
        let (_, problem) = tell(&facts).unwrap();
        assert_eq!((&*problem.title, problem.again), ("a.nix has a problem", Again::Helps));
        assert_eq!(&*problem.excerpt, "x\n  y");
        facts.set("input", "thing");
        let (_, problem) = tell(&facts).unwrap();
        assert_eq!((&*problem.title, problem.again), ("a.nix has a problem in thing", Again::AfterChange));
        assert_eq!(problem.source.as_deref(), Some("thing"));
    }
}
