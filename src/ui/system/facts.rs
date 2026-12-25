//! What can be chosen for the system: what stands on the page, in which order and in which words.

use std::collections::BTreeSet;

use super::super::words;
use crate::engine::switches::{COMPOSITORS, Catalog, Effect, KERNEL, SESSION, SHELL, SPLASH, Value, Values};

/// How something is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Switch,
    One,
    Several,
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
    /// They only matter while the whole is on.
    pub parts: Vec<Item>,
}

/// Rows that belong together, and what stands above them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub name: Option<String>,
    pub items: Vec<Item>,
}

/// What can be chosen, and what is chosen for the next build.
pub struct Known<'a> {
    pub catalog: &'a Catalog,
    pub values: &'a Values,
}

impl Item {
    fn new(key: &str, kind: Kind, text: &str) -> Self {
        Self { key: key.into(), name: title(key), text: text.into(), kind, parts: Vec::new() }
    }
}

impl Known<'_> {
    pub fn desktop(&self) -> Vec<Group> {
        self.only(vec![
            Item::new(COMPOSITORS, Kind::Several, "What the login screen offers"),
            Item::new(SESSION, Kind::One, "The first choice on the login screen"),
            Item::new(SHELL, Kind::One, "Draws the bar and the launcher"),
        ])
    }

    pub fn start(&self, has_preview: bool) -> Vec<Group> {
        let mut items = vec![
            Item::new(KERNEL, Kind::One, "The core of the system. Needs a restart"),
            Item::new(SPLASH, Kind::One, "The picture while the computer starts. Needs a restart"),
        ];
        if has_preview {
            let text = "It can also be used from the next start on, without a build";
            items.push(Item {
                name: "Look at the boot splash".into(),
                ..Item::new(SPLASH, Kind::Preview, text)
            });
        }
        self.only(items)
    }

    /// Those that the configuration has.
    fn only(&self, mut items: Vec<Item>) -> Vec<Group> {
        items.retain(|item| self.values.contains_key(&item.key));
        if items.is_empty() { Vec::new() } else { vec![Group { name: None, items }] }
    }

    /// The features by category, in the order of the catalog.
    pub fn features(&self) -> Vec<Group> {
        let features = || self.catalog.features.iter().filter(|one| self.values.contains_key(&one.name));
        let named = &self.catalog.categories;
        let others: BTreeSet<&String> =
            features().map(|one| &one.category).filter(|category| !named.contains(category)).collect();
        let groups = named.iter().chain(others).map(|category| {
            let items = features().filter(|one| one.category == *category).map(|one| {
                let parts = one.parts.iter().map(|part| Item {
                    name: title(&part.name),
                    ..Item::new(
                        &format!("{}.{}", one.name, part.name),
                        Kind::Switch,
                        &tidy(&part.description),
                    )
                });
                let text = sentences(&[&tidy(&one.description), needs(one.effect)]);
                Item { parts: parts.collect(), ..Item::new(&one.name, Kind::Switch, &text) }
            });
            Group { name: Some(category.clone()), items: items.collect() }
        });
        groups.filter(|group| !group.items.is_empty()).collect()
    }

    /// How many features are on, and how many there are.
    pub fn count(&self) -> (usize, usize) {
        let features = self.catalog.features.iter().filter_map(|one| self.values.get(&one.name));
        let all: Vec<bool> = features.map(|value| *value == Value::Switch(true)).collect();
        (all.iter().filter(|is_on| **is_on).count(), all.len())
    }

    /// Parts are on unless the file says something else.
    pub fn is_on(&self, key: &str) -> bool {
        self.values.get(key).is_none_or(|value| *value == Value::Switch(true))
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
        let choices = &self.catalog.choices;
        let mut options = match key {
            KERNEL => choices.kernel.clone(),
            COMPOSITORS => choices.compositors.clone(),
            SESSION => self.list(COMPOSITORS).to_vec(),
            SHELL => choices.shells.clone(),
            SPLASH => choices.plymouth_themes.clone(),
            _ => Vec::new(),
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
        self.catalog.current.get(key).zip(self.values.get(key)).is_some_and(|(now, then)| now != then)
    }
}

/// "gnome-tools" → "Gnome tools"
pub fn title(key: &str) -> String {
    match key {
        KERNEL => return "Kernel".into(),
        COMPOSITORS => return "Compositors".into(),
        SESSION => return "Starts with".into(),
        SHELL => return "Shell".into(),
        SPLASH => return "Boot splash".into(),
        _ => {}
    }
    let words = key.replace('.', ": ").replace('-', " ");
    let words: Vec<&str> = words.split(' ').map(|word| if word == "ai" { "AI" } else { word }).collect();
    words::sentence(&words.join(" "))
}

/// "Gaming off" or "Kernel: zen", for a change that waits.
pub fn says(key: &str, value: &Value) -> String {
    match value {
        Value::Switch(is_on) => format!("{} {}", title(key), if *is_on { "on" } else { "off" }),
        Value::Text(text) => format!("{}: {text}", title(key)),
        Value::List(list) => format!("{}: {}", title(key), list.join(" + ")),
    }
}

/// A description as a sentence without an end, because more can come after it.
fn tidy(description: &str) -> String {
    words::sentence(&description.replace('`', "")).trim_end_matches('.').into()
}

/// What it takes until a change is felt.
pub fn needs(effect: Effect) -> &'static str {
    match effect {
        Effect::Now => "",
        Effect::Relogin => "Needs a new login",
        Effect::Reboot => "Needs a restart",
    }
}

/// Sentences without an end, one after the other.
pub fn sentences(parts: &[&str]) -> String {
    let parts: Vec<&str> = parts.iter().copied().filter(|part| !part.is_empty()).collect();
    parts.join(". ")
}

/// The list with one more or one less. The last one stays.
pub fn turned(chosen: &[String], name: &str) -> Option<Vec<String>> {
    let mut list: Vec<String> = chosen.iter().filter(|other| *other != name).cloned().collect();
    if list.len() == chosen.len() {
        list.push(name.into());
    }
    (!list.is_empty()).then_some(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::switches::{Choices, Feature, Part};

    fn catalog() -> Catalog {
        let feature = |name: &str, category: &str, effect, parts: &[&str]| Feature {
            name: name.into(),
            category: category.into(),
            description: "with `everything`.".into(),
            effect,
            parts: parts.iter().map(|name| Part { name: (*name).into(), ..Part::default() }).collect(),
        };
        Catalog {
            categories: vec!["System".into(), "Apps".into()],
            features: vec![
                feature("games", "More", Effect::Now, &["old-consoles"]),
                feature("office", "Apps", Effect::Relogin, &[]),
                feature("elsewhere", "Apps", Effect::Now, &[]),
            ],
            choices: Choices { compositors: vec!["niri".into(), "mango".into()], ..Choices::default() },
            current: Values::from([("office".into(), Value::Switch(false))]),
            ..Catalog::default()
        }
    }

    fn values() -> Values {
        Values::from([
            ("games".into(), Value::Switch(false)),
            ("office".into(), Value::Switch(true)),
            (COMPOSITORS.into(), Value::List(vec!["mango".into(), "own".into()])),
            (SESSION.into(), Value::Text("mango".into())),
        ])
    }

    #[test]
    fn features_stand_in_the_order_of_the_catalog() {
        let (catalog, values) = (catalog(), values());
        let known = Known { catalog: &catalog, values: &values };
        let groups = known.features();
        let names: Vec<_> = groups.iter().map(|group| group.name.as_deref()).collect();
        // Nothing is in "System", and a feature that the file does not have cannot be switched.
        assert_eq!(names, [Some("Apps"), Some("More")]);
        assert_eq!(groups[0].items.len(), 1);
        assert_eq!(groups[0].items[0].text, "With everything. Needs a new login");
        let part = &groups[1].items[0].parts[0];
        assert_eq!((part.key.as_str(), part.name.as_str()), ("games.old-consoles", "Old consoles"));
        assert_eq!(known.count(), (1, 2));
    }

    #[test]
    fn only_what_the_file_has_can_be_chosen() {
        let (catalog, values) = (catalog(), values());
        let known = Known { catalog: &catalog, values: &values };
        let keys: Vec<String> = known.desktop().remove(0).items.into_iter().map(|item| item.key).collect();
        assert_eq!(keys, [COMPOSITORS, SESSION]);
        assert_eq!(known.start(true), []);
        assert_eq!(known.options(COMPOSITORS), ["niri", "mango", "own"]);
        assert_eq!(known.options(SESSION), ["mango", "own"]);
    }

    #[test]
    fn what_differs_from_the_running_system_waits() {
        let (catalog, values) = (catalog(), values());
        let known = Known { catalog: &catalog, values: &values };
        assert!(known.is_waiting("office"));
        assert!(!known.is_waiting("games"));
        assert!(known.is_on("games.old-consoles") && !known.is_on("games"));
    }

    #[test]
    fn one_compositor_stays() {
        let list = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<String>>();
        assert_eq!(turned(&list(&["niri"]), "mango"), Some(list(&["niri", "mango"])));
        assert_eq!(turned(&list(&["niri", "mango"]), "niri"), Some(list(&["mango"])));
        assert_eq!(turned(&list(&["niri"]), "niri"), None);
    }

    #[test]
    fn keys_become_words() {
        assert_eq!(title("gnome-tools"), "Gnome tools");
        assert_eq!(title("apps.ai"), "Apps: AI");
        assert_eq!(title(SPLASH), "Boot splash");
        assert_eq!(says("apps.office", &Value::Switch(false)), "Apps: office off");
        let list = Value::List(vec!["niri".into(), "mango".into()]);
        assert_eq!(says(COMPOSITORS, &list), "Compositors: niri + mango");
        assert_eq!(says(KERNEL, &Value::Text("zen".into())), "Kernel: zen");
    }
}
