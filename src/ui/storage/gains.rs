//! Ways to get more room than a clean up brings, the one that brings most first. Each says what becomes free if only
//! this one goes.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use gtk::{Align, pango::EllipsizeMode, prelude::*};

use super::{
    super::{
        App,
        page::{Page, What},
        pane::Pane,
        widgets::{column, label, leave, line, paragraph, px, set_text, text_button},
        words,
    },
    NAMES, Quiet, Silence, listed, name,
};
use crate::engine::{
    generations::Generation,
    history::Task,
    links::Link,
    store::split_name,
    usage::{Holder, SMALL, Usage},
};

#[derive(Clone, Debug, PartialEq)]
enum Way {
    Build(Link),
    /// These generations, and how many older ones there are.
    Older(BTreeSet<u32>, usize),
    /// Programs that nothing else needs any more.
    Running(Vec<String>),
    /// Files that are there twice. Nobody knows how much that is before somebody has looked for them.
    Twice,
}

/// A way, and what it brings.
#[derive(Clone, Debug, PartialEq)]
struct Gain {
    way: Way,
    /// Nothing if that is not known.
    size: Option<u64>,
    /// How large it is with everything that others need as well.
    whole: Option<u64>,
}

impl Gain {
    fn new(way: Way, size: u64) -> Self {
        Self { way, size: Some(size), whole: None }
    }

    /// Everything that brings something, the largest first.
    fn all(usage: &Usage, generations: &[Generation], keep: usize) -> Vec<Self> {
        let build = |Holder { link, whole, alone }: &Holder| Self {
            whole: Some(*whole),
            ..Self::new(Way::Build(link.clone()), *alone)
        };
        let mut gains: Vec<Self> = usage.holders.iter().map(build).collect();
        let (older, size) = usage.older_ones(generations, keep);
        let count = generations.iter().filter(|one| !one.is_protected()).count();
        gains.push(Self::new(Way::Older(older, count), size));
        let (running, size) = &usage.running;
        gains.push(Self::new(Way::Running(running.clone()), *size));
        gains.retain(|gain| gain.size >= Some(SMALL));
        gains.sort_by_key(|gain| std::cmp::Reverse(gain.size));
        if !usage.is_optimised && usage.total > 0 {
            gains.push(Self { way: Way::Twice, size: None, whole: None });
        }
        gains
    }

    /// What tells it from all others.
    fn key(&self) -> String {
        match &self.way {
            Way::Build(link) => link.target.clone(),
            Way::Older(..) => "older".into(),
            Way::Running(_) => "running".into(),
            Way::Twice => "twice".into(),
        }
    }

    fn title(&self) -> String {
        match &self.way {
            Way::Build(link) => name(link),
            Way::Older(numbers, _) => words::count(numbers.len(), "older generation"),
            Way::Running(_) => "Old programs that still run".into(),
            Way::Twice => "Files kept twice".into(),
        }
    }

    fn detail(&self) -> String {
        match &self.way {
            Way::Build(link) => {
                let made = link.made.map(|made| format!(", {}", words::age(made)));
                format!("{}{}", kind(link), made.unwrap_or_default())
            }
            Way::Older(numbers, count) if numbers.len() == *count => {
                "Your system can still go back one step".into()
            }
            Way::Older(numbers, count) => match count - numbers.len() {
                1 => "The newest of them stays".into(),
                stay => format!("The newest {stay} of them stay"),
            },
            Way::Running(names) if names.is_empty() => "Close them, or restart the computer".into(),
            Way::Running(names) => format!("Close {}", listed(names, NAMES)),
            Way::Twice => "One of each is enough. Takes some minutes".into(),
        }
    }

    /// More about it, for whoever points at it.
    fn hint(&self) -> String {
        match &self.way {
            Way::Build(link) => {
                let places: Vec<String> =
                    link.places.iter().map(|place| place.display().to_string()).collect();
                let whole = self.whole.map(words::size).unwrap_or_default();
                format!(
                    "{}\nIt needs {whole}. Most of that stays, because others need it as well",
                    places.join("\n")
                )
            }
            Way::Older(..) => "It becomes free with the next clean up after they are removed".into(),
            Way::Running(names) => {
                format!("{}\nThe next clean up gives the room back once they are closed", names.join(", "))
            }
            Way::Twice => "How much it brings is only known afterwards".into(),
        }
    }

    /// What the button says, and what that means. Some things only somebody else can do.
    fn action(&self) -> Option<(&'static str, &'static str)> {
        match &self.way {
            Way::Build(link) if link.can_go => {
                Some(("Let go", "Removes only the link. The next clean up gives the room back"))
            }
            Way::Older(..) => Some(("Choose", "Goes to the page Generations, with these chosen")),
            Way::Twice => Some(("Optimise", "Looks for them and keeps one of each")),
            Way::Build(_) | Way::Running(_) => None,
        }
    }

    fn act(self, app: &Rc<App>) {
        match self.way {
            Way::Build(link) => app.let_go_of(link),
            Way::Older(numbers, _) => {
                app.choices.borrow_mut().marked = numbers;
                app.changed_on(&[Page::Generations], What::CHOICE);
                app.go(Page::Generations);
            }
            Way::Twice => app.order(Task::Optimise),
            Way::Running(_) => {}
        }
    }
}

/// What a link leads to, in words.
fn kind(link: &Link) -> String {
    let (name, version) = split_name(&link.target);
    match name {
        _ if link.shell().is_some() => "The development shell of a project".into(),
        _ if name.starts_with("nixos-system-") => "A build of a whole system".into(),
        "home-manager-generation" => "A build of your home".into(),
        _ => format!("A build of {name} {version}").trim_end().into(),
    }
}

pub struct Gains {
    pub pane: Pane,
    app: Rc<App>,
    list: gtk::Box,
    rows: RefCell<BTreeMap<String, Entry>>,
    shared: gtk::Label,
    quiet: Quiet,
}

impl Gains {
    pub fn new(app: &Rc<App>) -> Self {
        let pane = Pane::new("Ways to get more room");
        let (list, shared) = (column(0.0), paragraph("", &["caption", "foot"]));
        shared.set_tooltip_text(Some(
            "Several of them need the same packages. Those are only free once none of them is left",
        ));
        pane.set_content(&list);
        pane.add_row(&shared);
        let (app, rows) = (Rc::clone(app), RefCell::default());
        Self { pane, app, list, rows, shared, quiet: Quiet::new() }
    }

    pub fn update(&self, app: &Rc<App>) {
        let data = app.data.borrow();
        let keep = app.settings.borrow().generations.keep;
        let gains = Gain::all(&data.usage, &data.generations, keep as usize);
        let nothing =
            Silence::Nothing("Nothing more to get back", "Only your system and your programs are left.");
        let silence = match Silence::of(app) {
            // The other pane says why.
            Some(Silence::Broken(_)) => {
                Some(Silence::Nothing("Not known", "“Measure” looks into the store once more."))
            }
            silence => silence.or_else(|| gains.is_empty().then_some(nothing)),
        };
        self.quiet.say(app, &self.pane, silence);

        let mut rows = self.rows.borrow_mut();
        rows.retain(|key, row| {
            let is_there = gains.iter().any(|gain| gain.key() == *key);
            if !is_there {
                leave(&row.widget);
            }
            is_there
        });
        // Letting go needs numbers that are not older than the links.
        let is_ready = !app.is_working() && app.slow.borrow().store.is_some();
        let mut above: Option<gtk::Widget> = None;
        for gain in gains {
            let row = rows.entry(gain.key()).or_insert_with(|| Entry::new(&self.app, &gain));
            if row.widget.parent().is_none() {
                self.list.insert_child_after(&row.widget, above.as_ref());
            } else if row.widget.prev_sibling() != above {
                self.list.reorder_child_after(&row.widget, above.as_ref());
            }
            row.show(gain, is_ready);
            above = Some(row.widget.clone().upcast());
        }
        let shared = data.usage.shared();
        let text = format!("{} more once all builds and old programs are gone", words::size(shared));
        set_text(&self.shared, &text);
        self.shared.set_visible(shared >= SMALL);
    }
}

/// One way: what it is, a button, and what it brings.
struct Entry {
    widget: gtk::Box,
    title: gtk::Label,
    detail: gtk::Label,
    action: gtk::Button,
    size: gtk::Label,
    gain: Rc<RefCell<Gain>>,
}

impl Entry {
    fn new(app: &Rc<App>, gain: &Gain) -> Self {
        let widget = line(12.0);
        widget.add_css_class("gain");
        widget.set_widget_name(&format!("gain {}", gain.key()));
        let words = column(0.0);
        words.set_hexpand(true);
        words.set_valign(Align::Center);
        let (title, detail) = (label("", &[]), paragraph("", &["caption"]));
        // All of it is needed to decide, so it takes a second line where there is no room for it.
        detail.set_lines(2);
        detail.set_ellipsize(EllipsizeMode::End);
        title.set_ellipsize(EllipsizeMode::Middle);
        words.append(&title);
        words.append(&detail);
        let gain = Rc::new(RefCell::new(gain.clone()));
        let (app, own) = (Rc::clone(app), Rc::clone(&gain));
        let action = text_button("", &["small"], move || {
            let gain = own.borrow().clone();
            gain.act(&app);
        });
        let size = label("", &["version"]);
        size.set_width_chars(8);
        size.set_xalign(1.0);
        size.set_ellipsize(EllipsizeMode::None);
        widget.append(&words);
        widget.append(&action);
        widget.append(&size);
        // Without a button, the row is as tall as the others.
        widget.set_height_request(px(ROW));
        Self { widget, title, detail, action, size, gain }
    }

    fn show(&self, gain: Gain, is_ready: bool) {
        set_text(&self.title, &gain.title());
        set_text(&self.detail, &gain.detail());
        self.widget.set_tooltip_text(Some(&gain.hint()));
        set_text(&self.size, &gain.size.map_or_else(|| "–".into(), words::size));
        if let Some((text, hint)) = gain.action() {
            if self.action.label().as_deref() != Some(text) {
                self.action.set_label(text);
            }
            self.action.set_tooltip_text(Some(hint));
            self.action
                .update_property(&[gtk::accessible::Property::Label(&format!("{text}: {}", gain.title()))]);
        }
        self.action.set_visible(gain.action().is_some());
        self.action.set_sensitive(is_ready || !matches!(gain.way, Way::Build(_) | Way::Twice));
        self.gain.replace(gain);
    }
}

/// How tall a row is at 100%.
const ROW: f32 = 46.0;

#[cfg(test)]
mod tests {
    use super::*;

    fn generations(count: u32) -> Vec<Generation> {
        let one = |number| Generation { number, is_running: number == count, ..Generation::default() };
        (1..=count).rev().map(one).collect()
    }

    fn holder(name: &str, places: &[&str], alone: u64) -> Holder {
        let target = format!("/nix/store/{}-{name}", "a".repeat(32));
        let link = Link { target, places: places.iter().map(Into::into).collect(), made: None, can_go: true };
        Holder { link, whole: alone * 10, alone }
    }

    fn usage() -> Usage {
        Usage {
            total: 100_000_000_000,
            free: 5_000_000_000,
            holders: vec![
                holder("nixos-system-desk-26.11", &["/srv/config/result"], 9_000_000_000),
                holder("tool-1.0", &["/srv/tool/result"], 900_000),
            ],
            // By how many generations stay.
            without_older: vec![4_000_000_000, 4_000_000_000, 3_000_000_000, 0],
            running: (vec!["mpv".into()], 60_000_000),
            ..Usage::default()
        }
    }

    #[test]
    fn the_largest_comes_first_and_nothing_is_empty() {
        let gains = Gain::all(&usage(), &generations(4), 10);
        let keys: Vec<String> = gains.iter().map(Gain::key).collect();
        let build = usage().holders[0].link.target.clone();
        assert_eq!(keys, [build.as_str(), "older", "running", "twice"]);
        assert_eq!(gains[1].title(), "2 older generations");
        assert_eq!(gains[1].detail(), "The newest of them stays");
        assert_eq!(gains[3].size, None);
        let clean = Usage { total: 1, is_optimised: true, ..Usage::default() };
        assert_eq!(Gain::all(&clean, &generations(1), 10), []);
    }

    #[test]
    fn what_nobody_can_do_here_has_no_button() {
        let mut usage = usage();
        usage.holders[0].link.can_go = false;
        let gains = Gain::all(&usage, &generations(4), 10);
        let texts: Vec<_> = gains.iter().map(|gain| gain.action().map(|(text, _)| text)).collect();
        assert_eq!(texts, [None, Some("Choose"), None, Some("Optimise")]);
    }

    #[test]
    fn builds_have_names() {
        let kind = |name: &str, place: &str| kind(&holder(name, &[place], 1).link);
        assert_eq!(kind("nixos-system-desk-26.11", "/srv/result"), "A build of a whole system");
        assert_eq!(kind("tool-1.0", "/srv/result"), "A build of tool 1.0");
        assert_eq!(kind("etc", "/srv/result"), "A build of etc");
        assert_eq!(
            kind("nix-shell-env", "/srv/tool/.direnv/flake-profile-1-link"),
            "The development shell of a project"
        );
    }
}
