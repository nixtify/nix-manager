//! What is different between two systems, the way people read it: plus for what is new, minus for what is gone.

use std::rc::Rc;

use gtk::{Align, glib, pango, prelude::*};

use super::{
    App,
    widgets::{button, card, clear, column, icon, label, line, paragraph, sides, titled},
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

/// The sign, the word and the class for a kind of change.
fn look(kind: Kind) -> (&'static str, &'static str, &'static str) {
    match kind {
        Kind::Added => ("+", "Added", "added"),
        Kind::Removed => ("−", "Removed", "removed"),
        Kind::Updated => ("~", "Changed", "changed"),
        Kind::Rebuilt => ("=", "Built again", "same"),
    }
}

/// "+2 −4 ~31", for places with little room. In a table, several of them below each other line up.
pub fn counts(changes: &Changes, is_table: bool) -> gtk::Box {
    let row = line(8.0);
    row.set_valign(Align::Center);
    for kind in [Kind::Added, Kind::Removed, Kind::Updated] {
        let (sign, name, class) = look(kind);
        let count = changes.count(kind);
        let number = label(&format!("{sign}{count}"), &["mono", if count > 0 { class } else { "quiet" }]);
        if is_table {
            number.set_width_chars(4);
            number.set_xalign(1.0);
        }
        number.set_ellipsize(pango::EllipsizeMode::None);
        number.set_tooltip_text(Some(name));
        row.append(&number);
    }
    row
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
    fn sought(&self) -> String {
        let choices = self.app.choices.borrow();
        let (title, text) = &choices.sought;
        if *title == self.title { text.clone() } else { String::new() }
    }

    fn show(self: &Rc<Self>) {
        let Some(place) = self.place.upgrade() else { return };
        clear(&place);
        let (filter, shows_all) = {
            let choices = self.app.choices.borrow();
            (choices.filter.filter(|kind| self.all.iter().any(|one| one.kind == *kind)), choices.shows_all)
        };
        let sought = self.sought().trim().to_lowercase();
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
                list.app.choices.borrow_mut().shows_all = true;
                let list = Rc::clone(&list);
                // Later, because the button is a part of what goes away.
                glib::idle_add_local_once(move || list.show());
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
        let filter = self.app.choices.borrow().filter.filter(|kind| changes.count(*kind) > 0);
        let mut first: Option<gtk::ToggleButton> = None;
        for kind in [None, Some(Kind::Added), Some(Kind::Removed), Some(Kind::Updated)] {
            let (sign, name, class, count) = match kind {
                None => ("", "All", "all", self.all.len()),
                Some(kind) => (look(kind).0, look(kind).1, look(kind).2, changes.count(kind)),
            };
            let text = match kind {
                Some(_) if super::narrow() => format!("{sign}{count}"),
                _ => format!("{name} {count}"),
            };
            let tab = gtk::ToggleButton::builder().label(text).active(filter == kind).build();
            tab.add_css_class(class);
            tab.set_tooltip_text(Some(name));
            tab.set_sensitive(count > 0);
            tab.set_group(first.as_ref());
            let list = Rc::clone(self);
            tab.connect_toggled(move |tab| {
                if tab.is_active() {
                    list.app.choices.borrow_mut().filter = kind;
                    list.show();
                }
            });
            first.get_or_insert_with(|| tab.clone());
            tabs.append(&tab);
        }
        tabs
    }

    fn seek(self: &Rc<Self>) -> gtk::Box {
        let row = line(10.0);
        row.add_css_class("seek");
        row.append(&icon("search"));
        let entry = gtk::Entry::builder().placeholder_text("Find a package").hexpand(true).build();
        entry.update_property(&[gtk::accessible::Property::Label("Find a package")]);
        entry.set_text(&self.sought());
        let list = Rc::clone(self);
        entry.connect_changed(move |entry| {
            list.app.choices.borrow_mut().sought = (list.title.clone(), entry.text().into());
            list.show();
        });
        // A page that is written anew gives the keyboard back, and GTK then selects what is there. The next letter
        // would replace it.
        if !self.sought().is_empty() {
            entry.connect_map(|entry| {
                let entry = entry.downgrade();
                glib::idle_add_local_once(move || {
                    if let Some(entry) = entry.upgrade() {
                        entry.set_position(-1);
                    }
                });
            });
        }
        row.append(&entry);
        row
    }
}

/// The whole list, with buttons that show only one kind of change.
pub fn section(app: &Rc<App>, content: &gtk::Box, title: &str, changes: &Changes, columns: usize) {
    let all: Vec<Change> =
        changes.list.iter().filter(|change| change.kind != Kind::Rebuilt).cloned().collect();
    if all.is_empty() && changes.settings == 0 {
        return;
    }
    let card = card(4.0);
    let place = column(4.0);
    let list =
        Rc::new(List { app: Rc::clone(app), title: title.into(), all, columns, place: place.downgrade() });
    if list.all.is_empty() {
        content.append(&titled(title, None, &card));
    } else {
        let filters = list.filters(changes);
        // There is no room for them beside the title.
        let aside = if super::narrow() {
            card.append(&filters);
            None
        } else {
            Some(filters.upcast_ref())
        };
        if list.all.len() > LONG {
            card.append(&list.seek());
        }
        card.append(&place);
        content.append(&titled(title, aside, &card));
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
        card.append(&words);
    }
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

/// The changes in one or more columns.
pub fn table(list: &[&Change], columns: usize) -> gtk::Box {
    // Wide enough for nearly all of them. A few long ones would take the room of every name.
    let usual = |version: fn(&Change) -> &str| {
        let mut lengths: Vec<usize> =
            list.iter().map(|change| version(change).chars().count()).filter(|length| *length > 0).collect();
        lengths.sort_unstable();
        lengths.get(lengths.len() * 9 / 10).copied().unwrap_or(0).clamp(LEAST, VERSION)
    };
    let layout = Layout {
        is_stacked: super::narrow(),
        versions: (columns < 3 && !super::narrow())
            .then(|| (usual(|change| &change.before), usual(|change| &change.after))),
        has_growth: list.iter().any(|change| !words::growth(change.growth).is_empty()),
    };
    let whole = sides(24.0);
    let count = if list.len() < 6 { 1 } else { columns };
    for part in list.chunks(list.len().div_ceil(count).max(1)) {
        let side = column(2.0);
        side.set_valign(Align::Start);
        for change in part {
            side.append(&row(change, &layout));
        }
        whole.append(&side);
    }
    whole
}

fn row(change: &Change, layout: &Layout) -> gtk::Box {
    let (sign, word, class) = look(change.kind);
    let row = line(10.0);
    row.add_css_class("diff");
    row.add_css_class(class);
    let sign = label(sign, &["mono", "sign"]);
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
fn newer(before: &str, after: &str) -> String {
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
