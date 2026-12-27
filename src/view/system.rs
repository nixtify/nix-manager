//! What can be switched: what stands on the page, in which order and in which words. All of that comes from the files with
//! the switches and from NixOS, and nothing is known here about single options.

use super::words;
use crate::engine::switches::{Switch, Switches, Value, Values, parts};

/// Where a switch stands that is above all categories of its file.
const NO_CATEGORY: &str = "General";
/// The option for the picture while the computer starts. It is the only one with something to look at.
const SPLASH: &str = "plymouth.theme";

/// How something is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Switch,
    One,
    Several,
    /// Only shown, because nobody knows what else can stand there.
    Fixed,
    /// Nothing to choose, only a look at what is chosen.
    Preview,
}

/// One row of the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub key: String,
    pub name: String,
    pub text: String,
    pub kind: Kind,
    /// They only matter while the whole is on. A part can have parts as well.
    pub parts: Vec<Item>,
}

/// The rows of one category.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub items: Vec<Item>,
}

/// What can be switched, and how everything is chosen for the next build.
pub struct Known<'a> {
    pub switches: &'a Switches,
    pub values: &'a Values,
}

impl Item {
    fn of(one: &Switch, name: String) -> Self {
        let kind = match one.value {
            Value::Switch(_) => Kind::Switch,
            _ if one.choices.is_empty() => Kind::Fixed,
            Value::Text(_) => Kind::One,
            Value::List(_) => Kind::Several,
        };
        // Without words that say more than the name, the option itself says the most.
        let about = one.about.strip_prefix("the ").unwrap_or(&one.about);
        let says_more = !about.is_empty() && !about.eq_ignore_ascii_case(&name);
        let text = if says_more { words::sentence(&one.about) } else { one.key.clone() };
        Self { key: one.key.clone(), name, text, kind, parts: Vec::new() }
    }

    fn rows(&self) -> usize {
        1 + self.parts.iter().map(Self::rows).sum::<usize>()
    }
}

impl Known<'_> {
    /// Everything by category, in the order of the files.
    pub fn groups(&self, has_preview: bool) -> Vec<Group> {
        let mut groups: Vec<(&str, Vec<&Switch>)> = Vec::new();
        for one in &self.switches.list {
            let name = if one.category.is_empty() { NO_CATEGORY } else { &one.category };
            match groups.iter_mut().find(|(other, _)| *other == name) {
                Some((_, own)) => own.push(one),
                None => groups.push((name, vec![one])),
            }
        }
        let group = |(name, own): (&str, Vec<&Switch>)| Group {
            name: name.into(),
            items: items(&own, None, has_preview),
        };
        groups.into_iter().map(group).collect()
    }

    /// How many switches are on, and how many there are. Parts belong to theirs.
    pub fn count(&self) -> (usize, usize) {
        let groups = self.groups(false);
        let items = groups.iter().flat_map(|group| &group.items).filter(|item| item.kind == Kind::Switch);
        let all: Vec<bool> = items.map(|item| self.is_on(&item.key)).collect();
        (all.iter().filter(|is_on| **is_on).count(), all.len())
    }

    pub fn is_on(&self, key: &str) -> bool {
        self.values.get(key) == Some(&Value::Switch(true))
    }

    /// The chosen one of several.
    pub fn text(&self, key: &str) -> &str {
        if let Some(Value::Text(text)) = self.values.get(key) { text } else { "" }
    }

    pub fn list(&self, key: &str) -> &[String] {
        if let Some(Value::List(list)) = self.values.get(key) { list } else { &[] }
    }

    /// What there is to choose from. What is chosen is always one of them.
    pub fn options(&self, key: &str) -> Vec<String> {
        let mut options = match self.switches.list_for(key) {
            Some(all) => self.list(&all.key).to_vec(),
            None => self.switches.get(key).map(|one| one.choices.clone()).unwrap_or_default(),
        };
        let chosen = match self.values.get(key) {
            Some(Value::Text(text)) => std::slice::from_ref(text),
            Some(Value::List(list)) => list,
            _ => &[],
        };
        let missing: Vec<String> = chosen.iter().filter(|one| !options.contains(one)).cloned().collect();
        options.extend(missing);
        options
    }

    /// Whether the running system still has something else.
    pub fn is_waiting(&self, key: &str) -> bool {
        self.values.get(key).is_some_and(|value| self.switches.is_waiting(key, value))
    }

    /// The list with one more or one less. `None` if the last one has to stay, because something else is chosen from it.
    pub fn turned(&self, key: &str, name: &str) -> Option<Vec<String>> {
        let chosen = self.list(key);
        let mut list: Vec<String> = chosen.iter().filter(|other| *other != name).cloned().collect();
        if list.len() == chosen.len() {
            list.push(name.into());
        }
        let is_needed = || {
            let needs = |one: &Switch| self.switches.list_for(&one.key).is_some_and(|all| all.key == key);
            self.switches.list.iter().any(needs)
        };
        (!list.is_empty() || !is_needed()).then_some(list)
    }

    /// Everything with one other value, and what had to change with it, in words.
    pub fn choose(&self, key: &str, value: Value) -> (Values, String) {
        let mut values = self.values.clone();
        values.insert(key.into(), value);
        let changed = self.switches.settle(&mut values).into_iter();
        let says = |key: String| format!("{} is now {}", title(&key), values[&key].text());
        let note = changed.map(says).collect::<Vec<_>>().join(". ");
        (values, note)
    }
}

/// Those that are parts of `above`, or of nothing, each with its own parts.
fn items(all: &[&Switch], above: Option<&str>, has_preview: bool) -> Vec<Item> {
    let own: Vec<&&Switch> = all.iter().filter(|one| part_of(all, &one.key) == above).collect();
    let keys: Vec<&str> = own.iter().map(|one| one.key.as_str()).collect();
    let mut rows = Vec::new();
    for (one, name) in own.into_iter().zip(titles(&keys)) {
        rows.push(Item { parts: items(all, Some(&one.key), has_preview), ..Item::of(one, name) });
        if has_preview && matches!(one.value, Value::Text(_)) && one.key.ends_with(SPLASH) {
            rows.push(Item {
                key: one.key.clone(),
                name: "Look at the boot splash".into(),
                text: "It can also be used from the next start on, without a build".into(),
                kind: Kind::Preview,
                parts: Vec::new(),
            });
        }
    }
    rows
}

/// The switch that this one is a part of: `a.b.c` and `a.b.c.enable` are parts of `a.b.enable`.
fn part_of<'a>(all: &[&'a Switch], key: &str) -> Option<&'a str> {
    let is_above = |other: &&&Switch| {
        let start = other.key.strip_suffix("enable").filter(|start| start.ends_with('.'));
        other.key != key
            && matches!(other.value, Value::Switch(_))
            && start.is_some_and(|start| key.starts_with(start))
    };
    all.iter().filter(is_above).map(|other| other.key.as_str()).max_by_key(|other| other.len())
}

/// How many of the groups stand on the left, if there are two columns. Both are about as tall then.
pub fn halves(groups: &[Group]) -> usize {
    // The name of a group needs room as well.
    let tall = |groups: &[Group]| -> usize {
        groups.iter().map(|group| 1 + group.items.iter().map(Item::rows).sum::<usize>()).sum()
    };
    let uneven = |count: &usize| tall(&groups[..*count]).abs_diff(tall(&groups[*count..]));
    (1..=groups.len()).min_by_key(uneven).unwrap_or(0)
}

/// "my.apps.gnome-tools.enable" → "Gnome tools"
pub fn title(key: &str) -> String {
    title_from(key, 1)
}

/// The same for several at once. Where two would be the same, there is more in front: "Apps: tools".
fn titles(keys: &[&str]) -> Vec<String> {
    let mut lengths = vec![1; keys.len()];
    loop {
        let titles: Vec<String> =
            keys.iter().zip(&lengths).map(|(key, length)| title_from(key, *length)).collect();
        let is_double = |at: usize| titles.iter().filter(|title| **title == titles[at]).count() > 1;
        let longer: Vec<usize> =
            (0..keys.len()).filter(|at| lengths[*at] < parts(keys[*at]).len() && is_double(*at)).collect();
        if longer.is_empty() {
            return titles;
        }
        longer.into_iter().for_each(|at| lengths[at] += 1);
    }
}

/// The last parts of a name as words.
fn title_from(key: &str, length: usize) -> String {
    let mut names = parts(key);
    if names.len() > 1 && names.last().is_some_and(|last| last == "enable") {
        names.pop();
    }
    let names: Vec<String> =
        names[names.len().saturating_sub(length)..].iter().map(|name| in_words(name)).collect();
    words::sentence(&names.join(": "))
}

/// "defaultSession" → "default session"
fn in_words(name: &str) -> String {
    let letters: Vec<char> = name.chars().collect();
    let mut text = String::new();
    for (at, letter) in letters.iter().enumerate() {
        let is_small = |at: Option<usize>| {
            at.and_then(|at| letters.get(at))
                .is_some_and(|letter| letter.is_lowercase() || letter.is_numeric())
        };
        // A new word starts after a small letter, and with the last large one of several: "SSHSupport".
        let is_start =
            letter.is_uppercase() && (is_small(at.checked_sub(1)) || at > 0 && is_small(Some(at + 1)));
        if is_start {
            text.push(' ');
        }
        text.push(if "-_".contains(*letter) { ' ' } else { *letter });
    }
    let word = |word: &str| match word {
        "ai" => "AI".into(),
        _ if word.chars().filter(|letter| letter.is_uppercase()).count() > 1 => word.to_string(),
        _ => word.to_lowercase(),
    };
    text.split_whitespace().map(word).collect::<Vec<_>>().join(" ")
}

/// "Gaming off" or "Kernel: zen", for changes that wait.
pub fn says(values: &Values) -> Vec<String> {
    let keys: Vec<&str> = values.keys().map(String::as_str).collect();
    let says = |(title, value): (String, &Value)| match value {
        Value::Switch(is_on) => format!("{title} {}", if *is_on { "on" } else { "off" }),
        Value::Text(text) => format!("{title}: {text}"),
        Value::List(list) if list.is_empty() => format!("{title}: none"),
        Value::List(list) => format!("{title}: {}", list.join(" + ")),
    };
    titles(&keys).into_iter().zip(values.values()).map(says).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: Value = Value::Switch(true);

    fn text(text: &str) -> Value {
        Value::Text(text.into())
    }

    fn texts(texts: &str) -> Value {
        Value::List(names(texts))
    }

    fn names(names: &str) -> Vec<String> {
        names.split_whitespace().map(str::to_string).collect()
    }

    fn switches() -> Switches {
        let desktops = "mango niri sway";
        let list = [
            ("", "my.gnome-tools.enable", ON, "", ""),
            ("Desktop", "my.desktops", texts("mango niri"), "What the login screen offers", desktops),
            ("Desktop", "my.login.defaultSession", text("mango"), "", desktops),
            ("Desktop", "boot.plymouth.theme", text("rings"), "", "rings dots"),
            ("Apps", "my.apps.enable", ON, "Everything", ""),
            ("Apps", "my.apps.office.enable", Value::Switch(false), "office", ""),
            ("Apps", "my.apps.office.fonts.enable", ON, "the fonts", ""),
            ("Apps", "services.office.enable", ON, "", ""),
            ("Apps", "my.appsBeside", text("a"), "", ""),
            ("General", "my.name", texts("a b"), "", ""),
        ];
        let list = list.into_iter().map(|(category, key, value, about, choices)| Switch {
            key: key.into(),
            file: "switches.nix".into(),
            category: category.into(),
            value,
            about: about.into(),
            choices: names(choices),
        });
        Switches { list: list.collect(), ..Switches::default() }
    }

    #[test]
    fn categories_and_parts() {
        let switches = switches();
        let known = Known { switches: &switches, values: &switches.values() };
        let groups = known.groups(true);
        let shown =
            |items: &[Item]| items.iter().map(|item| (item.name.clone(), item.kind)).collect::<Vec<_>>();
        let row = |name: &str, kind| (name.to_string(), kind);
        // A file without a category for everything has the same one as somebody who calls it so.
        assert_eq!(
            groups.iter().map(|group| &group.name[..]).collect::<Vec<_>>(),
            ["General", "Desktop", "Apps"]
        );
        assert_eq!(shown(&groups[0].items), [row("Gnome tools", Kind::Switch), row("Name", Kind::Fixed)]);
        let desktop = [
            row("Desktops", Kind::Several),
            row("Default session", Kind::One),
            row("Theme", Kind::One),
            row("Look at the boot splash", Kind::Preview),
        ];
        assert_eq!(shown(&groups[1].items), desktop);
        let apps = &groups[2].items;
        assert_eq!(
            shown(apps),
            [row("Apps", Kind::Switch), row("Office", Kind::Switch), row("Apps beside", Kind::Fixed)]
        );
        assert_eq!(shown(&apps[0].parts), [row("Office", Kind::Switch)]);
        assert_eq!(shown(&apps[0].parts[0].parts), [row("Fonts", Kind::Switch)]);
        // A text that only repeats the name says less than the option.
        let office = &apps[0].parts[0];
        assert_eq!((&apps[0].text[..], &office.text[..]), ("Everything", "my.apps.office.enable"));
        assert_eq!(office.parts[0].text, "my.apps.office.fonts.enable");
        assert_eq!(known.count(), (3, 3));
        assert_eq!((halves(&groups), halves(&groups[..1]), halves(&[])), (2, 1, 0));
    }

    #[test]
    fn choices_that_belong_together() {
        let switches = switches();
        let mut values = switches.values();
        let known = Known { switches: &switches, values: &values };
        assert_eq!(known.options("my.desktops"), names("mango niri sway"));
        assert_eq!(known.options("my.login.defaultSession"), names("mango niri"));
        assert_eq!(known.turned("my.desktops", "sway"), Some(names("mango niri sway")));
        let (chosen, note) = known.choose("my.desktops", texts("niri"));
        assert_eq!(note, "Default session is now niri");
        assert_eq!(known.choose("my.gnome-tools.enable", Value::Switch(false)).1, "");
        values = chosen;
        values.insert("boot.plymouth.theme".into(), text("own"));
        let known = Known { switches: &switches, values: &values };
        // One of them has to be there for the login screen.
        assert_eq!(known.turned("my.desktops", "niri"), None);
        assert_eq!(known.turned("my.name", "a").and_then(|_| known.turned("my.name", "b")), Some(names("a")));
        assert_eq!(known.options("boot.plymouth.theme"), names("rings dots own"));
    }

    #[test]
    fn names_become_words() {
        for (key, words) in [
            ("my.gnome-tools.enable", "Gnome tools"),
            ("my.apps.ai.enable", "AI"),
            ("services.openssh.settings.PasswordAuthentication", "Password authentication"),
            ("programs.gnupg.agent.enableSSHSupport", "Enable SSH support"),
            ("programs.\"7zz\".enable", "7zz"),
            ("enable", "Enable"),
        ] {
            assert_eq!(title(key), words);
        }
        assert_eq!(titles(&["a.tools.enable", "b.tools.enable", "c"]), ["A: tools", "B: tools", "C"]);
        assert_eq!(titles(&["a.tools.enable", "a.tools"]), ["A: tools", "A: tools"]);
        let values = [
            ("my.apps.office.enable", Value::Switch(false)),
            ("my.desktops", texts("niri mango")),
            ("my.kernel", text("zen")),
            ("my.words", texts("")),
            ("services.office.enable", ON),
        ];
        let values = values.into_iter().map(|(key, value)| (key.to_string(), value)).collect();
        let said = [
            "Apps: office off",
            "Desktops: niri + mango",
            "Kernel: zen",
            "Words: none",
            "Services: office on",
        ];
        assert_eq!(says(&values), said);
    }
}
