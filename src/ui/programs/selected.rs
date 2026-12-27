//! Everything about the chosen program: what to know before anything else, how it looks, what it takes and why it is here.
//! What is longer than a line is folded.

use std::rc::Rc;

use gtk::prelude::*;

use super::{
    super::{
        App,
        widgets::{
            Slot, Wrap, column, copy_text, icon, icon_button, label, line, paragraph, remark, set_text,
            whole_on_hover,
        },
    },
    album::Album,
    facts::{Answer, Facts},
    fold::Fold,
    gallery::Gallery,
    places::Places,
};
use crate::{
    engine::index::Found,
    view::{
        about,
        subject::{Standing, Subject, Warning},
    },
};

/// While nobody knows how large something is.
const WAITING: &str = "calculating";
/// Why not, says the pointer above it.
const UNKNOWN: &str = "not known";

/// A name and what there is to say about it. Without anything to say, it is not there.
struct Fact {
    widget: gtk::Box,
    text: gtk::Label,
}

impl Fact {
    fn new(name: &str) -> Self {
        let (widget, text) = (line(8.0), label("", &[]));
        whole_on_hover(&text);
        widget.append(&label(name, &["dim"]));
        widget.append(&text);
        Self { widget, text }
    }

    fn show(&self, text: &str) {
        self.widget.set_visible(!text.is_empty());
        set_text(&self.text, text);
    }
}

pub struct Selected {
    pub widget: gtk::Box,
    app: Rc<App>,
    places: Rc<Places>,
    warnings: Slot<Vec<Warning>>,
    pub gallery: Rc<Gallery>,
    facts: Wrap,
    licence: Fact,
    command: Fact,
    source: Fact,
    why: Fact,
    size: Fact,
    retry: gtk::Button,
    links: Slot<Vec<(&'static str, String)>>,
    module: Fold,
    line: Slot<Option<String>>,
    about: Fold,
    text: gtk::Label,
}

impl Selected {
    pub fn new(app: &Rc<App>, album: &Rc<Album>, places: &Rc<Places>, retry: impl Fn() + 'static) -> Self {
        let widget = column(0.0);
        widget.add_css_class("selected");
        let (warnings, gallery) = (Slot::new(), Gallery::new(app, album));
        let facts = Wrap::with_lines(20.0, 6.0);
        facts.add_css_class("facts");
        let [licence, command, source, why, size] =
            ["licence", "command", "from", "here for", "size"].map(Fact::new);
        let retry = icon_button("refresh", "Ask Nix again", retry);
        retry.add_css_class("small");
        size.widget.append(&retry);
        // The size is known last, so nothing stands behind it.
        for fact in [&licence, &command, &source, &why, &size] {
            facts.append(&fact.widget);
        }
        let (links, line) = (Slot::new(), Slot::new());
        let (module, about) = (Fold::new(app, "module"), Fold::new(app, "about"));
        module.inside.append(&line.place);
        let text = paragraph("", &["dim"]);
        text.set_selectable(true);
        text.set_can_focus(false);
        about.inside.append(&text);
        widget.append(&warnings.place);
        widget.append(&gallery.widget);
        widget.append(&facts);
        widget.append(&links.place);
        for fold in [&places.fold, &module, &about] {
            widget.append(&fold.widget);
        }
        Self {
            widget,
            app: Rc::clone(app),
            places: Rc::clone(places),
            warnings,
            gallery,
            facts,
            licence,
            command,
            source,
            why,
            size,
            retry,
            links,
            module,
            line,
            about,
            text,
        }
    }

    pub fn show(&self, subject: &Subject, facts: &Facts) {
        let entry = subject.found.as_ref().map(Found::entry);
        let details = facts.details.known();
        self.warnings.show(subject.warnings(details), |place, warnings| self.write_warnings(place, warnings));
        let shots = subject.look.as_ref().map(|look| look.shots.as_slice()).unwrap_or_default();
        self.gallery.show(shots, self.app.choices.borrow().programs.picture);
        self.show_facts(subject, facts);

        let revision = subject.found.as_ref().map(Found::revision).unwrap_or_default();
        let links = [
            ("Web page", entry.as_ref().map(|entry| entry.page.to_string())),
            ("News", details.map(|details| details.changelog.clone())),
            ("Recipe", details.and_then(|details| details.source(revision))),
        ];
        let links = links.into_iter().filter_map(|(name, page)| Some((name, page?)));
        let links = links.filter(|(_, page)| page.starts_with("http")).collect();
        self.links.show(links, |place, links| self.write_links(place, links));

        let is_choice = subject.has_module(details) && self.app.data.borrow().home.lists().is_some();
        self.places.show(subject, is_choice);
        let line = subject.module(details).filter(|_| !is_choice);
        self.module.widget.set_visible(line.is_some());
        self.module.show(&self.app, "NixOS can set it up, which does more than the package alone", false);
        self.line.show(line, |place, line| {
            if let Some(line) = line {
                place.append(&paragraph(
                    "This line in your configuration does it, in place of the program:",
                    &["dim"],
                ));
                place.append(&to_copy(&self.app, line));
            }
        });
        let text = details.map(about::prose).unwrap_or_default();
        self.about.widget.set_visible(!text.is_empty());
        self.about.show(&self.app, text.lines().next().unwrap_or_default(), true);
        set_text(&self.text, &text);
    }

    fn show_facts(&self, subject: &Subject, facts: &Facts) {
        let (entry, details) = (subject.found.as_ref().map(Found::entry), facts.details.known());
        let is_free = entry.as_ref().is_none_or(|entry| entry.is_free);
        self.licence.show(&details.map(|details| about::licence(details, is_free)).unwrap_or_default());
        self.command.show(details.map(|details| details.program.as_str()).unwrap_or_default());
        let source = match &subject.standing {
            Standing::Mine { entry, .. } => entry.source.as_str(),
            _ => "",
        };
        self.source.show(source);
        // That it is in a list stands above.
        let is_brought = subject.standing == Standing::Free && subject.is_here();
        self.why.show(&facts.reason.known().filter(|_| is_brought).map(about::why).unwrap_or_default());
        let is_here = subject.is_here();
        let size =
            if is_here { says(&facts.reason, about::takes) } else { says(&facts.weight, about::brings) };
        self.size.show(&if is_here || entry.is_some() { size } else { String::new() });
        let problem = if is_here { facts.reason.problem() } else { facts.weight.problem() };
        let reason = problem.map(|problem| format!("{} {}", problem.title, problem.text()));
        self.size.widget.set_tooltip_text(reason.as_deref());
        self.retry.set_visible(problem.is_some());
        self.facts.set_visible(is_here || entry.is_some());
    }

    fn write_links(&self, place: &gtk::Box, links: &[(&'static str, String)]) {
        let row = line(16.0);
        row.add_css_class("links");
        for (name, page) in links {
            let content = line(4.0);
            content.append(&label(name, &[]));
            content.append(&icon("link"));
            let (app, address) = (Rc::clone(&self.app), page.clone());
            let link =
                gtk::Button::builder().child(&content).css_classes(["open"]).tooltip_text(page).build();
            link.connect_clicked(move |_| app.open_page(&address));
            row.append(&link);
        }
        place.append(&row);
    }

    fn write_warnings(&self, place: &gtk::Box, warnings: &[Warning]) {
        for warning in warnings {
            let whole = column(4.0);
            whole.append(&paragraph(&warning.text, if warning.is_bad { &["bad"] } else { &[] }));
            if !warning.advice.is_empty() {
                whole.append(&paragraph(warning.advice, &[]));
            }
            if let Some(text) = &warning.line {
                whole.append(&to_copy(&self.app, text));
            }
            place.append(&remark(&whole, warning.is_bad));
        }
    }
}

/// A line for a file of the configuration, with a button that copies it.
pub fn to_copy(app: &Rc<App>, text: &str) -> gtk::Box {
    let row = line(8.0);
    let words = paragraph(text, &["mono"]);
    words.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    words.set_selectable(true);
    row.append(&words);
    let (app, copied) = (Rc::clone(app), text.to_string());
    let copy = icon_button("copy", "Copy this line", move || {
        copy_text(&copied);
        app.tell("Copied", false);
    });
    copy.add_css_class("small");
    row.append(&copy);
    row
}

/// An answer in words, also as long as there is none.
fn says<T>(answer: &Answer<T>, words: fn(&T) -> String) -> String {
    match answer {
        Answer::Asking => WAITING.into(),
        Answer::Known(answer) => words(answer),
        Answer::Nothing => String::new(),
        Answer::Failed(_) => UNKNOWN.into(),
    }
}
