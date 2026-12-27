//! The upper end of the details: what the chosen program is, where it stands, and what can be done with it. It stays
//! where it is while everything below it scrolls.

use std::rc::Rc;

use gtk::prelude::*;

use super::{
    super::widgets::{column, label, line, paragraph, set_text},
    acts::Acts,
    album::Album,
    face::Face,
    facts::Facts,
};
use crate::{
    engine::index::Found,
    view::subject::{Standing, Subject},
};

/// The side of the icon at 100%.
const ICON: f32 = 48.0;

pub struct Top {
    pub widget: gtk::Box,
    face: Rc<Face>,
    title: gtk::Label,
    /// What a list calls it, its version, and where it stands.
    state: gtk::Label,
    about: gtk::Label,
}

impl Top {
    pub fn new(album: &Rc<Album>, acts: &Acts) -> Self {
        let (widget, row, words) = (column(0.0), line(16.0), column(0.0));
        widget.add_css_class("top");
        let face = Face::new(album, ICON);
        let (title, state) = (label("", &["heading"]), paragraph("", &["dim"]));
        words.set_valign(gtk::Align::Center);
        words.set_hexpand(true);
        words.append(&title);
        words.append(&state);
        row.append(&face.widget);
        row.append(&words);
        let about = paragraph("", &["dim", "about"]);
        widget.append(&row);
        widget.append(&about);
        widget.append(&acts.widget);
        Self { widget, face, title, state, about }
    }

    /// With `has_icons`, there is a place for one, also if this program has none.
    pub fn show(&self, subject: &Subject, facts: &Facts, has_icons: bool) {
        let (look, entry) = (subject.look.as_ref(), subject.found.as_ref().map(Found::entry));
        let attribute = entry.as_ref().map_or(subject.name.as_str(), |entry| entry.attribute);
        let title = look.map_or("", |look| &look.title);
        let title = if title.is_empty() { attribute } else { title };
        self.face.widget.set_visible(has_icons);
        self.face.show(look.and_then(|look| look.icon.as_ref()));
        set_text(&self.title, title);

        // Both names are there if it calls itself something else than a list does.
        let name = if title == attribute { "" } else { attribute };
        let named = [name, &subject.version(facts.weight.known())].join(" ");
        let parts = [named.trim(), &subject.state()].map(str::to_string);
        let state = parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ");
        self.state.set_visible(!state.is_empty());
        set_text(&self.state, &state);

        let about = match &entry {
            Some(entry) if entry.description.eq_ignore_ascii_case(title) => "",
            Some(entry) => entry.description,
            // One from somewhere else is in no list of packages.
            None if subject.is_unknown && !matches!(subject.standing, Standing::Mine { .. }) => {
                "There is no package with this name"
            }
            None => "",
        };
        self.about.set_visible(!about.is_empty());
        set_text(&self.about, about);
    }
}
