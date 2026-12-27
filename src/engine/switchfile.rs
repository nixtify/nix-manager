//! The text of one file with switches. It is a module for NixOS like any other, so it works without this program too.
//! Whatever it sets to `true` or `false`, to a text or to a list of texts is a switch, by the whole name of the option.
//! Everything else in it is left alone. A change touches only the letters of one value. Then the text is read again, and
//! counts only if nothing but this value is different.

use std::{collections::BTreeMap, ops::Range};

use rnix::{NodeOrToken, Root, SyntaxKind, SyntaxNode};
use serde::{Deserialize, Serialize};

use super::{
    explain::Problem,
    syntax::{heading, is_binding, mistake, part, plain_text, range},
};

/// The line that makes switches of what a file sets. Nothing else is ever changed.
pub const MARK: &str = "# nix-manager: switches";
/// What a module can have besides settings.
const OTHERS: [&str; 8] =
    ["imports", "options", "disabledModules", "freeformType", "_module", "_file", "_class", "key"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Switch(bool),
    Text(String),
    List(Vec<String>),
}

/// By the whole name of the option, such as `programs.steam.enable`.
pub type Values = BTreeMap<String, Value>;

impl Value {
    pub fn text(&self) -> String {
        match self {
            Self::Switch(true) => "On".into(),
            Self::Switch(false) => "Off".into(),
            Self::Text(text) => text.clone(),
            Self::List(list) => list.join(", "),
        }
    }
}

/// Something that the file sets.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub key: String,
    pub value: Value,
    /// Empty for a line above all categories.
    pub category: String,
    /// What somebody has written behind it.
    pub remark: String,
}

/// Everything that a file sets, in the order of its text, each with the place of its value.
type Layout = Vec<(Setting, Range<usize>)>;

/// The parts of a name, without quotes.
pub fn parts(key: &str) -> Vec<String> {
    let mut is_quoted = false;
    let is_dot = |letter: char| {
        is_quoted ^= letter == '"';
        letter == '.' && !is_quoted
    };
    key.split(is_dot).map(|part| part.trim_matches('"').to_string()).collect()
}

pub fn read(file: &str, text: &str) -> Result<Vec<Setting>, Problem> {
    Ok(layout(file, text)?.into_iter().map(|(setting, _)| setting).collect())
}

fn layout(file: &str, text: &str) -> Result<Layout, Problem> {
    let tree = Root::parse(text);
    if let Some(error) = tree.errors().first() {
        return Err(mistake(file, text, &error.to_string()));
    }
    let set = body(tree.syntax()).ok_or_else(|| {
        let advice = "Its settings have to stand in one set: “{ … }: { … }”.";
        Problem::new(format!("{file} is no plain module"), advice)
    })?;
    let mut layout = Layout::new();
    walk(text, &set, &[], "", &mut layout);
    Ok(layout)
}

/// The set that a module is: the file itself, or what its function gives.
fn body(node: SyntaxNode) -> Option<SyntaxNode> {
    match node.kind() {
        SyntaxKind::NODE_ATTR_SET => Some(node),
        SyntaxKind::NODE_ROOT
        | SyntaxKind::NODE_PAREN
        | SyntaxKind::NODE_LAMBDA
        | SyntaxKind::NODE_WITH
        | SyntaxKind::NODE_LET_IN => body(node.last_child()?),
        _ => None,
    }
}

/// Goes through a set and those in it. A category counts until the next one, or until the set ends that it stands in.
fn walk(text: &str, set: &SyntaxNode, above: &[String], category: &str, layout: &mut Layout) {
    let mut category = category.to_string();
    for part in set.children_with_tokens() {
        let node = match part {
            NodeOrToken::Node(node) if is_binding(&node) => node,
            NodeOrToken::Token(token) if token.kind() == SyntaxKind::TOKEN_COMMENT => {
                category = heading(text, &token.text_range().into()).map_or(category, str::to_string);
                continue;
            }
            _ => continue,
        };
        let Some((name, value)) = names(&node).zip(node.last_child()) else { continue };
        let mut name = [above, &name].concat();
        if name.first().is_some_and(|first| first == "config") {
            name.remove(0);
        }
        if name.first().is_some_and(|first| OTHERS.contains(&first.as_str())) {
            continue;
        }
        if value.kind() == SyntaxKind::NODE_ATTR_SET {
            walk(text, &value, &name, &category, layout);
        } else if let Some(found) = plain(&value) {
            let key = name.iter().map(|name| self::part(name)).collect::<Vec<_>>().join(".");
            let remark = remark(text, range(&node).end);
            layout.push((Setting { key, value: found, category: category.clone(), remark }, range(&value)));
        }
    }
}

/// The name in front of a value. `None` if a part of it has to be worked out.
fn names(binding: &SyntaxNode) -> Option<Vec<String>> {
    let name = |node: SyntaxNode| match node.kind() {
        SyntaxKind::NODE_IDENT => Some(node.text().to_string()),
        _ => plain_text(&node),
    };
    binding.first_child()?.children().map(name).collect()
}

/// A value that says what it is. Whatever has to be worked out is none.
fn plain(value: &SyntaxNode) -> Option<Value> {
    match value.kind() {
        SyntaxKind::NODE_IDENT if value.text() == "true" => Some(Value::Switch(true)),
        SyntaxKind::NODE_IDENT if value.text() == "false" => Some(Value::Switch(false)),
        SyntaxKind::NODE_STRING => plain_text(value).map(Value::Text),
        SyntaxKind::NODE_LIST => {
            value.children().map(|one| plain_text(&one)).collect::<Option<_>>().map(Value::List)
        }
        _ => None,
    }
}

fn remark(text: &str, end: usize) -> String {
    let rest = text[end..].lines().next().unwrap_or_default().trim_start();
    if rest.starts_with('#') { rest.trim_matches(['#', ' ', '\t']).into() } else { String::new() }
}

/// The text with another value. Every other letter stays as it is.
pub fn change(file: &str, text: &str, key: &str, value: &Value) -> Result<String, Problem> {
    let before = layout(file, text)?;
    let mut own = before.iter().filter(|(setting, _)| setting.key == key);
    let Some((setting, place)) = own.next() else {
        let advice = format!("Somebody has changed {file} in the meantime.");
        return Err(Problem::new(format!("{key} is not in this file any more"), advice));
    };
    if own.next().is_some() {
        return Err(set_twice(key, &[file, file]));
    }
    let written = match (&setting.value, value) {
        (Value::Switch(_), Value::Switch(is_on)) => is_on.to_string(),
        (Value::Text(_), Value::Text(text)) => quoted(text),
        (Value::List(old), Value::List(new)) => list(&text[place.clone()], old, new).unwrap_or_default(),
        _ => String::new(),
    };
    let after = format!("{}{written}{}", &text[..place.start], &text[place.end..]);
    let is_wanted = |now: &Layout| {
        let same = |((one, _), (other, _)): (&(Setting, _), &(Setting, _))| {
            let value = if one.key == key { value } else { &one.value };
            *other == Setting { value: value.clone(), ..one.clone() }
        };
        now.len() == before.len() && before.iter().zip(now).all(same)
    };
    // The rest is there letter by letter, but a strange value could have made something else of it.
    if layout(file, &after).is_ok_and(|now| is_wanted(&now)) {
        return Ok(after);
    }
    let advice = format!(
        "It is written in a way that only you can change. Open {file} and do it there. Nothing was written."
    );
    Err(Problem::new(format!("{key} cannot be changed here"), advice))
}

pub fn set_twice(key: &str, files: &[&str; 2]) -> Problem {
    let [one, other] = files;
    let place = if one == other { format!("twice in {one}") } else { format!("in {one} and in {other}") };
    Problem::new(format!("{key} is set {place}"), "Take one of them out, then try again.")
}

fn quoted(text: &str) -> String {
    let mut written = text.replace('\\', "\\\\").replace('"', "\\\"").replace("${", "\\${");
    for (letter, sign) in [('\n', "\\n"), ('\r', "\\r"), ('\t', "\\t")] {
        written = written.replace(letter, sign);
    }
    format!("\"{written}\"")
}

/// The letters of a list with other texts in it. What stays keeps its line and what is written behind it.
fn list(text: &str, old: &[String], new: &[String]) -> Option<String> {
    let tree = Root::parse(text).syntax();
    let places: Vec<Range<usize>> = tree.first_child()?.children().map(|one| range(&one)).collect();
    // The start of the new one, as far as it is there already in this order. Everything after that is added.
    let mut kept = 0;
    let stays: Vec<bool> = old
        .iter()
        .map(|one| {
            let stays = new.get(kept) == Some(one);
            kept += usize::from(stays);
            stays
        })
        .collect();
    let added: Vec<String> = new[kept..].iter().map(|one| quoted(one)).collect();
    if places.is_empty() {
        return Some(format!("{}{} ]", text.strip_suffix(']')?, added.join(" ")));
    }
    // New ones come after the last one that stays, else in the place of the first one.
    let last = stays.iter().rposition(|stays| *stays).unwrap_or(0);
    let mut changed = text.to_string();
    for (at, place) in places.iter().enumerate().rev() {
        let line = own_line(text, place);
        if at == last {
            let (end, new) = match &line {
                Some(line) => {
                    let margin = &text[line.start..place.start];
                    let end = if text[line.clone()].ends_with("\r\n") { "\r\n" } else { "\n" };
                    (line.end, added.iter().map(|one| format!("{margin}{one}{end}")).collect::<String>())
                }
                None => (place.end, added.iter().map(|one| format!(" {one}")).collect()),
            };
            changed.insert_str(end, &new);
        }
        if !stays[at] {
            let space = usize::from(text[place.end..].starts_with(' '));
            changed.replace_range(line.unwrap_or(place.start..place.end + space), "");
        }
    }
    Some(changed)
}

/// The whole line of something that has one for itself, with what is written behind it.
fn own_line(text: &str, place: &Range<usize>) -> Option<Range<usize>> {
    let start = text[..place.start].rfind('\n')? + 1;
    let end = place.end + text[place.end..].find('\n')? + 1;
    let after = text[place.end..end].trim();
    let is_alone = text[start..place.start].trim().is_empty() && (after.is_empty() || after.starts_with('#'));
    is_alone.then_some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"# nix-manager: switches
{ config, lib, ... }:
{
  imports = [ ];
  my.kernel = "latest"; # Needs a restart

  # Desktop
  # Everything that somebody can see.
  my.desktop.compositors = [ "mango" "niri" ];
  my.desktop.defaultSession = "mango";

  # my.old.enable = true;
  services = {
    flatpak.enable = true;

    # Servers
    openssh = { enable = false; settings.PasswordAuthentication = lib.mkForce false; };
    "my.own".port = 22;
  };
  programs."7zz".enable = true;
  programs.${config.my.name}.enable = true;
  my.fonts = [ "a${config.my.name}" ];
  my.motd = "It's \"${"fine"}\"";
  my.words = ''
    many = true;
  '';
}
"#;

    fn on(is_on: bool) -> Value {
        Value::Switch(is_on)
    }

    fn text(text: &str) -> Value {
        Value::Text(text.into())
    }

    fn texts(texts: &str) -> Value {
        Value::List(texts.split_whitespace().map(str::to_string).collect())
    }

    fn change(text: &str, key: &str, value: Value) -> Result<String, String> {
        super::change("switches.nix", text, key, &value).map_err(|problem| problem.title)
    }

    #[test]
    fn what_is_a_switch() {
        let found = read("switches.nix", FILE).unwrap();
        let found: Vec<_> =
            found.iter().map(|one| (&one.category[..], &one.key[..], one.value.clone())).collect();
        let wanted = [
            ("", "my.kernel", text("latest")),
            ("Desktop", "my.desktop.compositors", texts("mango niri")),
            ("Desktop", "my.desktop.defaultSession", text("mango")),
            ("Desktop", "services.flatpak.enable", on(true)),
            ("Servers", "services.openssh.enable", on(false)),
            ("Desktop", "programs.\"7zz\".enable", on(true)),
        ];
        assert_eq!(found, wanted);
        assert_eq!(read("", FILE).unwrap()[0].remark, "Needs a restart");
        assert_eq!(parts("services.\"my.own\".enable"), ["services", "my.own", "enable"]);
    }

    #[test]
    fn all_ways_to_write_a_module() {
        let ways = [
            "{ a.b = true; }",
            "{ ... }: { a = { b = true; }; }",
            "{ lib, ... }: with lib; { config.a.b = true; options.a.c = false; }",
            "{ lib, ... }: let c = false; in { config = { a.b = true; }; }",
        ];
        for way in ways {
            let found = read("a.nix", way).unwrap();
            assert_eq!((found.len(), &found[0].key[..]), (1, "a.b"));
            assert_eq!(change(way, "a.b", on(false)).unwrap(), way.replace("b = true", "b = false"));
        }
        assert_eq!(read("a.nix", "{ a = lib.mkIf true { b = true; }; }").unwrap(), []);
        assert_eq!(read("a.nix", "[ ]").unwrap_err().title, "a.nix is no plain module");
        assert_eq!(read("a.nix", "{\n  a = ;\n}").unwrap_err().reason, "Line 2 cannot be read.");
    }

    #[test]
    fn only_the_value_changes() {
        let is_only = |key: &str, value: Value, old: &str, new: &str| {
            assert_eq!(FILE.matches(old).count(), 1, "{old}");
            assert_eq!(change(FILE, key, value).unwrap(), FILE.replace(old, new));
        };
        is_only("my.kernel", text("zen"), "\"latest\"", "\"zen\"");
        is_only("services.openssh.enable", on(true), "enable = false", "enable = true");
        is_only("my.desktop.compositors", texts("niri"), "\"mango\" \"niri\"", "\"niri\"");
        is_only("my.desktop.compositors", texts("niri mango"), "\"mango\" \"niri\"", "\"niri\" \"mango\"");
        assert_eq!(change(FILE, "my.kernel", text("latest")).unwrap(), FILE);
        // Whatever a text says, it stays a text.
        for strange in ["a\"; evil = \"", "${evil}", "\\", "a\nb", "$${a}", ""] {
            let after = change(FILE, "my.kernel", text(strange)).unwrap();
            assert_eq!(read("", &after).unwrap()[0].value, text(strange));
        }
    }

    #[test]
    fn lists_with_many_lines() {
        let long =
            "{\n  a = [\n    \"one\" # best\n    # Others\n    \"two\"\n    \"three\"\n  ]; # words\n}\n";
        let after = |new: &str| change(long, "a", texts(new)).unwrap();
        assert_eq!(
            after("one three four"),
            long.replace("    \"two\"\n", "").replace("ee\"\n", "ee\"\n    \"four\"\n")
        );
        assert_eq!(after("two three"), long.replace("    \"one\" # best\n", ""));
        // What somebody has written between the lines stays, whatever comes and goes.
        assert_eq!(after("four"), "{\n  a = [\n    \"four\"\n    # Others\n  ]; # words\n}\n");
        assert_eq!(after(""), "{\n  a = [\n    # Others\n  ]; # words\n}\n");
        assert_eq!(change("{ a = [ ]; }", "a", texts("one two")).unwrap(), "{ a = [ \"one\" \"two\" ]; }");
        let short = |new: &str| change("{ a = [ \"one\" \"two\" ]; }", "a", texts(new)).unwrap();
        assert_eq!((short(""), short("three")), ("{ a = [ ]; }".into(), "{ a = [ \"three\" ]; }".into()));
        assert_eq!(change("{ a = [\"one\"]; }", "a", texts("two")).unwrap(), "{ a = [ \"two\"]; }");
    }

    #[test]
    fn strange_changes_are_refused() {
        let twice = FILE.replace("# my.old", "my.kernel = \"lts\"; #");
        assert_eq!(
            change(&twice, "my.kernel", text("zen")).unwrap_err(),
            "my.kernel is set twice in switches.nix"
        );
        assert_eq!(change(&twice, "services.flatpak.enable", on(false)).unwrap().matches("lts").count(), 1);
        assert_eq!(change(FILE, "my.kernel", on(true)).unwrap_err(), "my.kernel cannot be changed here");
        assert_eq!(change(FILE, "my.old", on(true)).unwrap_err(), "my.old is not in this file any more");
    }
}
