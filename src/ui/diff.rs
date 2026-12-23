//! What is different between two systems, the way people read it: plus for what is new, minus for what is gone.

use std::rc::Rc;

use gtk::{Align, pango, prelude::*};

use super::{
    App,
    widgets::{Section, button, column, label, line, paragraph, sides},
    words,
};
use crate::engine::store::{Change, Changes, Kind};

/// How many packages are listed before somebody asks for all of them.
const FIRST: usize = 60;
/// A list that is longer than this would make the window slow, and nobody reads it.
const MOST: usize = 800;

/// The sign, the word and the class for a kind of change.
fn look(kind: Kind) -> (&'static str, &'static str, &'static str) {
    match kind {
        Kind::Added => ("+", "Added", "added"),
        Kind::Removed => ("−", "Removed", "removed"),
        Kind::Updated => ("~", "Changed", "changed"),
        Kind::Rebuilt => ("=", "Built again", "same"),
    }
}

/// "+2 −4 ~31", for places with little room.
pub fn counts(changes: &Changes) -> gtk::Box {
    let row = line(10.0);
    row.set_valign(Align::Center);
    for kind in [Kind::Added, Kind::Removed, Kind::Updated] {
        let (sign, name, class) = look(kind);
        let count = changes.count(kind);
        let number = label(&format!("{sign}{count}"), &["mono", if count > 0 { class } else { "quiet" }]);
        number.set_tooltip_text(Some(name));
        row.append(&number);
    }
    row
}

/// The whole list, with buttons that show only one kind of change.
pub fn section(app: &Rc<App>, content: &gtk::Box, title: &str, changes: &Changes, columns: usize) {
    let all: Vec<&Change> = changes.list.iter().filter(|change| change.kind != Kind::Rebuilt).collect();
    if all.is_empty() && changes.settings == 0 {
        return;
    }
    let filter = app.choices.borrow().filter.filter(|kind| changes.count(*kind) > 0);
    let tabs = line(4.0);
    tabs.add_css_class("filters");
    for kind in [None, Some(Kind::Added), Some(Kind::Removed), Some(Kind::Updated)] {
        let (name, count, class) = match kind {
            None => ("All", all.len(), "all"),
            Some(kind) => (look(kind).1, changes.count(kind), look(kind).2),
        };
        let tab =
            gtk::ToggleButton::builder().label(format!("{name} {count}")).active(filter == kind).build();
        tab.add_css_class(class);
        tab.set_sensitive(count > 0);
        let choosing = Rc::clone(app);
        tab.connect_clicked(move |_| {
            choosing.choices.borrow_mut().filter = kind;
            let app = Rc::clone(&choosing);
            // Later, because the button is part of the page that is written anew.
            gtk::glib::idle_add_local_once(move || app.refresh());
        });
        tabs.append(&tab);
    }
    let section = Section::with(content, title, &tabs);
    let limit = if app.choices.borrow().shows_all { MOST } else { FIRST };
    let wanted: Vec<&Change> =
        all.into_iter().filter(|change| filter.is_none_or(|kind| change.kind == kind)).collect();
    if !wanted.is_empty() {
        section.add(&table(&wanted[..wanted.len().min(limit)], columns));
    }
    let hidden = wanted.len().saturating_sub(limit);
    if hidden > 0 && limit == FIRST {
        let showing = Rc::clone(app);
        let more = button("chevron", &format!("Show {hidden} more"), &["ghost"], move || {
            showing.choices.borrow_mut().shows_all = true;
            showing.refresh();
        });
        more.set_halign(Align::Center);
        section.add(&more);
    }
    let mut rest = Vec::new();
    if hidden > 0 && limit > FIRST {
        rest.push(format!("{hidden} more"));
    }
    let rebuilt = changes.count(Kind::Rebuilt);
    if rebuilt > 0 {
        rest.push(format!("{} built again without a new version", words::count(rebuilt, "package")));
    }
    if changes.settings > 0 {
        rest.push(words::count(changes.settings, "changed settings file"));
    }
    if !rest.is_empty() {
        content.append(&paragraph(&format!("Also: {}", rest.join(", ")), &["caption"]));
    }
}

/// The changes in one or more columns.
pub fn table(list: &[&Change], columns: usize) -> gtk::Box {
    let whole = sides(24.0);
    let count = if list.len() < 6 { 1 } else { columns };
    for part in list.chunks(list.len().div_ceil(count).max(1)) {
        let side = column(2.0);
        side.set_valign(Align::Start);
        for change in part {
            side.append(&row(change));
        }
        whole.append(&side);
    }
    whole
}

fn row(change: &Change) -> gtk::Box {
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
    row.append(&name);
    row.append(&versions(&change.before, &change.after));
    let growth = words::growth(change.growth);
    let size = label(&growth, &["mono", if change.growth > 0 { "more" } else { "less" }]);
    size.set_width_chars(9);
    size.set_xalign(1.0);
    row.append(&size);
    row
}

/// "1.4.7 → 1.4.8" with only the 8 in color, because that is what is new.
pub fn versions(before: &str, after: &str) -> gtk::Label {
    let escape = |text: &str| gtk::glib::markup_escape_text(text).to_string();
    let color = super::look().palette.primary;
    let text = match (before, after) {
        (one, "") | ("", one) => escape(one),
        _ => {
            let (same, new) = after.split_at(words::first_difference(before, after));
            let (same, new) = (escape(same), escape(new));
            format!("{} → {same}<span foreground=\"{color}\" weight=\"600\">{new}</span>", escape(before))
        }
    };
    let label = label("", &["mono", "quiet"]);
    label.set_markup(&text);
    label.set_xalign(1.0);
    label.set_ellipsize(pango::EllipsizeMode::Middle);
    label
}
