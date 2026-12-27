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
        words,
    },
    album::Album,
    facts::{Answer, Facts},
    fold::Fold,
    gallery::Gallery,
    places::Places,
    subject::{Standing, Subject, Warning},
};
use crate::engine::{details::Details, index::Found, store::Reason, weight::Weight};

/// While nobody knows how large something is.
const WAITING: &str = "calculating";
/// Why not, says the pointer above it.
const UNKNOWN: &str = "not known";
/// Nobody reads more than this in a pane.
const LONGEST: usize = 1500;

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
        self.warnings.show(subject.warnings(facts), |place, warnings| self.write_warnings(place, warnings));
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

        let is_choice = subject.has_module(facts) && self.app.data.borrow().home.lists().is_some();
        self.places.show(subject, is_choice);
        let line = subject.module(facts).filter(|_| !is_choice);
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
        let text = details.map(prose).unwrap_or_default();
        self.about.widget.set_visible(!text.is_empty());
        self.about.show(&self.app, text.lines().next().unwrap_or_default(), true);
        set_text(&self.text, &text);
    }

    fn show_facts(&self, subject: &Subject, facts: &Facts) {
        let (entry, details) = (subject.found.as_ref().map(Found::entry), facts.details.known());
        let is_free = entry.as_ref().is_none_or(|entry| entry.is_free);
        let licence = details.map(|details| match is_free || is_unfree(&details.licence) {
            true => details.licence.clone(),
            false => format!("{}, not free", details.licence),
        });
        self.licence.show(&licence.unwrap_or_default());
        self.command.show(details.map(|details| details.program.as_str()).unwrap_or_default());
        let source = match &subject.standing {
            Standing::Mine { entry, .. } => entry.source.as_str(),
            _ => "",
        };
        self.source.show(source);
        // That it is in a list stands above.
        let is_brought = subject.standing == Standing::Free && subject.question.here.is_some();
        self.why.show(&facts.reason.known().filter(|_| is_brought).map(why).unwrap_or_default());
        let is_here = subject.question.here.is_some();
        let size = if is_here { takes(&facts.reason) } else { brings(&facts.weight) };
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

fn is_unfree(licence: &str) -> bool {
    licence.to_lowercase().starts_with("unfree")
}

/// How much something needs that is here.
fn takes(reason: &Answer<Reason>) -> String {
    match reason {
        Answer::Asking => WAITING.into(),
        Answer::Known(reason) => match reason.freed {
            Some(freed) => {
                format!("{}, removing it frees {}", words::size(reason.size), words::size(freed))
            }
            None => words::size(reason.size),
        },
        Answer::Nothing => String::new(),
        Answer::Failed(_) => UNKNOWN.into(),
    }
}

/// What comes with something that is not here.
fn brings(weight: &Answer<Weight>) -> String {
    let weight = match weight {
        Answer::Asking => return WAITING.into(),
        Answer::Known(weight) => weight,
        Answer::Nothing => return String::new(),
        Answer::Failed(_) => return UNKNOWN.into(),
    };
    let mut parts = Vec::new();
    if weight.download > 0 {
        parts.push(format!("{} to download", words::size(weight.download)));
        parts.push(format!("{} on the disk", words::size(weight.unpacked)));
    }
    if weight.builds > 0 {
        parts.push(format!("{} to build here", words::count(weight.builds, "package")));
    }
    if parts.is_empty() { "nothing to download, it is on the disk".into() } else { parts.join(", ") }
}

/// What has brought something that nobody has chosen.
fn why(reason: &Reason) -> String {
    let way = reason.way.iter().map(String::as_str).filter(|part| *part != "system-path");
    match way.collect::<Vec<_>>().as_slice() {
        [] => String::new(),
        [_] => "your system, it is in the configuration".into(),
        [above @ .., _] => above.join(" › "),
    }
}

/// The whole description, and who takes care of the package.
fn prose(details: &Details) -> String {
    let people = details.maintainers.iter().map(|name| format!("@{name}"));
    let people = people.chain(details.teams.iter().map(|name| format!("team {name}")));
    let people = people.collect::<Vec<_>>().join(", ");
    let people = if people.is_empty() { people } else { format!("Kept by {people}") };
    let parts = [plain(&details.description), people];
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n")
}

/// Descriptions have line breaks and marks as in Markdown. Only paragraphs and lists are kept of that.
fn plain(text: &str) -> String {
    let mut prose = String::new();
    for line in text.lines().map(str::trim) {
        let item = line.strip_prefix("- ").or(line.strip_prefix("* "));
        match (item, prose.is_empty() || prose.ends_with('\n')) {
            _ if line.is_empty() => {
                if !prose.is_empty() && !prose.ends_with("\n\n") {
                    prose.push_str(if prose.ends_with('\n') { "\n" } else { "\n\n" });
                }
                continue;
            }
            (Some(_), false) => prose.push('\n'),
            (None, false) => prose.push(' '),
            _ => {}
        }
        if item.is_some() {
            prose.push_str("· ");
        }
        prose.push_str(&item.unwrap_or(line).replace(['`', '*'], ""));
    }
    let end = prose.trim_end().len();
    prose.truncate(end);
    if let Some((end, _)) = prose.char_indices().nth(LONGEST) {
        prose.truncate(end);
        prose.push('…');
    }
    prose
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_are_easy_to_read() {
        let text = "mpv is a player, based on the\n**MPlayer** and `mplayer2`.\n\n\nIt has:\n- one\n- two\n  lines\n";
        assert_eq!(
            plain(text),
            "mpv is a player, based on the MPlayer and mplayer2.\n\nIt has:\n· one\n· two lines"
        );
        assert_eq!(plain(""), "");
        assert_eq!(plain(&"ä".repeat(2000)).chars().count(), LONGEST + 1);
        let details = |text: &str, teams: &[&str]| Details {
            description: text.into(),
            maintainers: vec!["one".into()],
            teams: teams.iter().map(|name| name.to_string()).collect(),
            ..Details::default()
        };
        assert_eq!(prose(&details("A player.", &["two"])), "A player.\n\nKept by @one, team two");
        assert_eq!(prose(&details("", &[])), "Kept by @one");
    }

    #[test]
    fn what_comes_with_it() {
        let weight = |download, builds| {
            let weight = Weight { download, unpacked: 2 * download, builds, ..Weight::default() };
            brings(&Answer::Known(weight))
        };
        assert_eq!(weight(0, 0), "nothing to download, it is on the disk");
        assert_eq!(weight(0, 1), "1 package to build here");
        assert_eq!(weight(84_000_000, 0), "84.0 MB to download, 168.0 MB on the disk");
        assert_eq!(brings(&Answer::Asking), WAITING);
    }

    #[test]
    fn why_it_is_here() {
        let why = |way: &[&str]| {
            let way = way.iter().map(|part| part.to_string()).collect();
            super::why(&Reason { way, size: 1, freed: None })
        };
        assert_eq!(why(&["system-path", "mpv", "ffmpeg"]), "mpv");
        assert_eq!(why(&["system-path", "ffmpeg"]), "your system, it is in the configuration");
        assert_eq!(why(&["etc", "steam", "ffmpeg"]), "etc › steam");
    }
}
