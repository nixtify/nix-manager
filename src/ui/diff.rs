//! What is different between two systems, the way people read it: plus for what is new, minus for what is gone.

use std::{cell::Cell, rc::Rc};

use gtk::{Align, glib, pango, prelude::*};

use super::{
    App,
    seek::Seek,
    widgets::{button, clear, column, label, line, paragraph, px, set_class, set_text, sides},
    words,
};
use crate::engine::store::{Change, Changes, Kind};

/// How many packages are listed before somebody asks for all of them.
const FIRST: usize = 60;
/// A list that is longer than this would make the window slow, and nobody reads it.
const MOST: usize = 800;
/// With more than this, it helps to look for a name.
const LONG: usize = 20;
/// Letters of a version that have room in a column. Longer ones lose their middle.
const VERSION: usize = 14;
/// Ordinary versions like "26.11.0" are always whole.
const LEAST: usize = 8;

/// The kinds that people count.
pub const KINDS: [Kind; 3] = [Kind::Added, Kind::Removed, Kind::Updated];

/// How a kind of change is shown.
pub struct Sign {
    pub letter: &'static str,
    pub word: &'static str,
    pub class: &'static str,
}

pub fn sign(kind: Kind) -> Sign {
    let (letter, word, class) = match kind {
        Kind::Added => ("+", "Added", "added"),
        Kind::Removed => ("−", "Removed", "removed"),
        Kind::Updated => ("~", "Changed", "changed"),
        Kind::Rebuilt => ("=", "Built again", "same"),
    };
    Sign { letter, word, class }
}

/// "+2 −4 ~31", for places with little room. In a table, several of them below each other line up.
pub fn counts(counts: [usize; 3], is_table: bool) -> gtk::Box {
    let row = line(8.0);
    row.set_valign(Align::Center);
    for (kind, count) in KINDS.into_iter().zip(counts) {
        let sign = sign(kind);
        let classes = ["mono", if count > 0 { sign.class } else { "quiet" }];
        let number = label(&format!("{}{count}", sign.letter), &classes);
        if is_table {
            number.set_width_chars(4);
            number.set_xalign(1.0);
        }
        number.set_ellipsize(pango::EllipsizeMode::None);
        number.set_tooltip_text(Some(sign.word));
        row.append(&number);
    }
    row
}

/// What somebody has chosen for one list.
#[derive(Clone, Default)]
pub struct Choice {
    /// The only kind of change that is shown.
    filter: Option<Kind>,
    sought: String,
    shows_all: bool,
}

/// A list that changes while somebody types, without the page around it.
struct List {
    app: Rc<App>,
    title: String,
    all: Vec<Change>,
    columns: usize,
    /// Not the box itself, because the buttons in it know the list.
    place: glib::WeakRef<gtk::Box>,
}

impl List {
    fn choice(&self) -> Choice {
        self.app.choices.borrow().changes.get(&self.title).cloned().unwrap_or_default()
    }

    fn choose(self: &Rc<Self>, change: impl FnOnce(&mut Choice)) {
        change(self.app.choices.borrow_mut().changes.entry(self.title.clone()).or_default());
        self.show();
    }

    fn show(self: &Rc<Self>) {
        let Some(place) = self.place.upgrade() else { return };
        clear(&place);
        let Choice { filter, sought, shows_all } = self.choice();
        let filter = filter.filter(|kind| self.all.iter().any(|one| one.kind == *kind));
        let sought = sought.trim().to_lowercase();
        let is_wanted = |change: &&Change| {
            filter.is_none_or(|kind| change.kind == kind) && change.name.to_lowercase().contains(&sought)
        };
        let wanted: Vec<&Change> = self.all.iter().filter(is_wanted).collect();
        if wanted.is_empty() {
            let text = format!("Nothing here is called “{sought}”");
            let nothing = label(&text, &["dim"]);
            nothing.add_css_class("diff");
            place.append(&nothing);
            return;
        }
        let limit = if shows_all { MOST } else { FIRST };
        place.append(&table(&wanted[..wanted.len().min(limit)], self.columns));
        let hidden = wanted.len().saturating_sub(limit);
        if hidden > 0 && !shows_all {
            let list = Rc::clone(self);
            let more = button("chevron", &format!("Show {hidden} more"), &["ghost"], move || {
                let list = Rc::clone(&list);
                // Later, because the button is a part of what goes away.
                glib::idle_add_local_once(move || list.choose(|choice| choice.shows_all = true));
            });
            more.set_halign(Align::Center);
            place.append(&more);
        } else if hidden > 0 {
            place.append(&label(&format!("and {hidden} more"), &["caption"]));
        }
    }

    /// Buttons that show only one kind of change.
    fn filters(self: &Rc<Self>, changes: &Changes) -> gtk::Box {
        let tabs = line(2.0);
        tabs.add_css_class("filters");
        let filter = self.choice().filter.filter(|kind| changes.count(*kind) > 0);
        let mut first: Option<gtk::ToggleButton> = None;
        for kind in std::iter::once(None).chain(KINDS.map(Some)) {
            let Sign { letter, word, class } =
                kind.map_or(Sign { letter: "", word: "All", class: "all" }, sign);
            let count = kind.map_or(self.all.len(), |kind| changes.count(kind));
            let text = match kind {
                Some(_) if super::narrow() => format!("{letter}{count}"),
                _ => format!("{word} {count}"),
            };
            let tab = gtk::ToggleButton::builder().label(text).active(filter == kind).build();
            tab.add_css_class(class);
            tab.set_tooltip_text(Some(word));
            tab.set_sensitive(count > 0);
            tab.set_group(first.as_ref());
            let list = Rc::clone(self);
            tab.connect_toggled(move |tab| {
                if tab.is_active() {
                    list.choose(|choice| choice.filter = kind);
                }
            });
            first.get_or_insert_with(|| tab.clone());
            tabs.append(&tab);
        }
        tabs
    }

    fn seek(self: &Rc<Self>) -> gtk::Box {
        let list = Rc::clone(self);
        let seek = Seek::new("Find a package", move |text| {
            list.choose(|choice| choice.sought = text.into());
        });
        seek.set(&self.choice().sought);
        seek.widget
    }
}

/// The whole list, with buttons that show only one kind of change, for a place that is inside of a frame already.
pub fn part(app: &Rc<App>, content: &gtk::Box, title: &str, changes: &Changes, columns: usize) {
    let (head, body) = (line(8.0), column(4.0));
    head.set_margin_bottom(super::widgets::px(4.0));
    let filters = fill(app, &body, title, changes, columns);
    if body.first_child().is_none() {
        return;
    }
    let name = label(title, &["section"]);
    name.set_hexpand(true);
    head.append(&name);
    if let Some(filters) = filters {
        head.append(&filters);
    }
    content.append(&head);
    content.append(&body);
}

/// Writes the list and what else is different. The buttons go beside the title, unless there is no room for them.
fn fill(app: &Rc<App>, body: &gtk::Box, title: &str, changes: &Changes, columns: usize) -> Option<gtk::Box> {
    let all: Vec<Change> =
        changes.list.iter().filter(|change| change.kind != Kind::Rebuilt).cloned().collect();
    if all.is_empty() && changes.settings == 0 {
        return None;
    }
    let place = column(4.0);
    let list =
        Rc::new(List { app: Rc::clone(app), title: title.into(), all, columns, place: place.downgrade() });
    let mut aside = None;
    if !list.all.is_empty() {
        let filters = list.filters(changes);
        if super::narrow() {
            body.append(&filters);
        } else {
            aside = Some(filters);
        }
        if list.all.len() > LONG {
            body.append(&list.seek());
        }
        body.append(&place);
        list.show();
    }
    let mut rest = Vec::new();
    let rebuilt = changes.count(Kind::Rebuilt);
    if rebuilt > 0 {
        rest.push(format!("{} built again in the same version", words::count(rebuilt, "package")));
    }
    if changes.settings > 0 {
        rest.push(words::count(changes.settings, "changed settings file"));
    }
    let growth = words::growth(changes.growth);
    if !growth.is_empty() {
        rest.push(format!("{growth} on the disk"));
    }
    if !rest.is_empty() {
        let text = words::sentence(&rest.join(", "));
        let words = paragraph(&text, &["caption"]);
        if !list.all.is_empty() {
            words.set_margin_top(super::widgets::px(6.0));
        }
        words.set_margin_start(super::widgets::px(8.0));
        body.append(&words);
    }
    aside
}

/// How the rows of one list look, so that they line up.
struct Layout {
    /// The name and the versions below each other, because there is no room beside each other.
    is_stacked: bool,
    /// Letters of the old and the new version. `None` where columns would take too much room.
    versions: Option<(usize, usize)>,
    /// Whether anything says how much it grows. A guess never does.
    has_growth: bool,
}

/// How many letters fit nearly all of these versions. A few long ones would take the room of every name.
pub fn usual<'a>(versions: impl Iterator<Item = &'a str>) -> usize {
    let mut lengths: Vec<usize> =
        versions.map(|version| version.chars().count()).filter(|length| *length > 0).collect();
    lengths.sort_unstable();
    lengths.get(lengths.len() * 9 / 10).copied().unwrap_or(0).clamp(LEAST, VERSION)
}

/// The widgets of a row in a long list of changes: a sign, a name, and what was before and what comes after.
pub struct Line {
    pub widget: gtk::Box,
    pub name: gtk::Label,
    sign: gtk::Label,
    before: gtk::Label,
    arrow: gtk::Label,
    after: gtk::Label,
    /// Letters of what was before and of what comes after, so that all rows line up.
    widths: Rc<Cell<(usize, usize)>>,
}

impl Line {
    pub fn new(widths: &Rc<Cell<(usize, usize)>>) -> Self {
        let widget = gtk::Box::builder()
            .spacing(px(10.0))
            .css_classes(["diff"])
            .accessible_role(gtk::AccessibleRole::ListItem)
            .build();
        let (sign, name) = (label("", &["mono", "sign"]), label("", &[]));
        name.set_hexpand(true);
        let arrow = label("", &["mono", "quiet"]);
        arrow.set_width_chars(1);
        let [before, after] = [["mono", "quiet"], ["mono", "after"]].map(|classes| label("", &classes));
        for version in [&before, &after] {
            version.set_ellipsize(pango::EllipsizeMode::Middle);
        }
        for part in [&sign, &name, &before, &arrow, &after] {
            widget.append(part);
        }
        Self { widget, name, sign, before, arrow, after, widths: Rc::clone(widths) }
    }

    /// Without a kind, the row is about something else than a change.
    pub fn show(&self, kind: Option<Kind>, name: &str, before: &str, after: &str) {
        for each in [Kind::Added, Kind::Removed, Kind::Updated, Kind::Rebuilt] {
            set_class(&self.widget, sign(each).class, kind == Some(each));
        }
        let sign = kind.map(sign);
        set_text(&self.sign, sign.as_ref().map_or("", |sign| sign.letter));
        self.sign.set_tooltip_text(sign.map(|sign| sign.word));
        set_text(&self.name, name);
        set_text(&self.before, before);
        let is_change = matches!(kind, Some(Kind::Updated | Kind::Rebuilt)) && !before.is_empty();
        set_text(&self.arrow, if is_change { "→" } else { "" });
        if is_change {
            self.after.set_markup(&newer(before, after));
        } else {
            set_text(&self.after, after);
        }
        let (old, new) = self.widths.get();
        for (text, version, width) in [(&self.before, before, old), (&self.after, after, new)] {
            text.set_width_chars(width as i32);
            text.set_max_width_chars(width as i32);
            text.set_tooltip_text((version.chars().count() > width).then_some(version));
        }
    }
}

/// The changes in one or more columns. They are read from left to right, so more of them only come in below.
pub fn table(list: &[&Change], columns: usize) -> gtk::Box {
    let usual = |version: fn(&Change) -> &str| usual(list.iter().map(|change| version(change)));
    let layout = Layout {
        is_stacked: super::narrow(),
        versions: (columns < 3 && !super::narrow())
            .then(|| (usual(|change| &change.before), usual(|change| &change.after))),
        has_growth: list.iter().any(|change| !words::growth(change.growth).is_empty()),
    };
    let whole = sides(24.0);
    let count = if list.len() < 6 { 1 } else { columns };
    for start in 0..count {
        let side = column(2.0);
        side.set_valign(Align::Start);
        for change in list.iter().skip(start).step_by(count) {
            side.append(&row(change, &layout));
        }
        whole.append(&side);
    }
    whole
}

fn row(change: &Change, layout: &Layout) -> gtk::Box {
    let Sign { letter, word, class } = sign(change.kind);
    let row = line(10.0);
    row.add_css_class("diff");
    row.add_css_class(class);
    let sign = label(letter, &["mono", "sign"]);
    sign.set_tooltip_text(Some(word));
    row.append(&sign);
    let name = label(&change.name, if change.is_chosen { &[] } else { &["dim"] });
    name.set_hexpand(true);
    if !change.is_chosen {
        name.set_tooltip_text(Some("A part of other packages"));
    }
    if layout.is_stacked {
        let words = column(0.0);
        words.append(&name);
        let versions = versions(&change.before, &change.after);
        versions.set_xalign(0.0);
        words.append(&versions);
        row.append(&words);
    } else {
        row.append(&name);
        match layout.versions {
            Some(widths) => row.append(&aligned(change, widths)),
            None => row.append(&versions(&change.before, &change.after)),
        }
    }
    if layout.has_growth {
        let size =
            label(&words::growth(change.growth), &["mono", if change.growth > 0 { "more" } else { "less" }]);
        size.set_width_chars(9);
        size.set_xalign(1.0);
        row.append(&size);
    }
    row
}

/// The old version, an arrow and the new one, each in a column of its own.
fn aligned(change: &Change, (old, new): (usize, usize)) -> gtk::Box {
    let both = line(8.0);
    let part = |text: &gtk::Label, width: usize| {
        text.set_xalign(0.0);
        text.set_width_chars(width as i32);
        text.set_max_width_chars(width as i32);
        text.set_ellipsize(pango::EllipsizeMode::Middle);
        both.append(text);
    };
    if change.before.chars().count() > old || change.after.chars().count() > new {
        both.set_tooltip_text(Some(&match (change.before.as_str(), change.after.as_str()) {
            (one, "") | ("", one) => one.to_string(),
            (before, after) => format!("{before} → {after}"),
        }));
    }
    let is_change = !change.before.is_empty() && !change.after.is_empty();
    let before = label(&change.before, &["mono", if is_change { "quiet" } else { "old" }]);
    part(&before, old);
    // Where nothing is ever removed or changed, there is no first column.
    if old > 0 && new > 0 {
        part(&label(if is_change { "→" } else { "" }, &["mono", "quiet"]), 1);
    }
    let after = label("", &["mono", if is_change { "quiet" } else { "new" }]);
    after.set_markup(&newer(&change.before, &change.after));
    part(&after, new);
    both
}

/// The new version, with what is new about it in color.
pub fn newer(before: &str, after: &str) -> String {
    let escape = |text: &str| glib::markup_escape_text(text).to_string();
    if before.is_empty() || after.is_empty() {
        return escape(after);
    }
    let (same, new) = after.split_at(words::first_difference(before, after));
    let color = super::look().palette.primary;
    format!("{}<span foreground=\"{color}\" weight=\"600\">{}</span>", escape(same), escape(new))
}

/// "1.4.7 → 1.4.8" with only the 8 in color, because that is what is new.
pub fn versions(before: &str, after: &str) -> gtk::Label {
    let old = glib::markup_escape_text(before);
    let text = match (before, after) {
        (_, "") => old.to_string(),
        ("", _) => newer(before, after),
        _ => format!("{old} → {}", newer(before, after)),
    };
    let label = label("", &["mono", "quiet"]);
    label.set_markup(&text);
    label.set_xalign(1.0);
    label.set_ellipsize(pango::EllipsizeMode::Middle);
    label
}
