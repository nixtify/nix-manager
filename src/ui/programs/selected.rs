//! Everything about the chosen program: what it is, what it takes, why it is here, and what to know before adding it.

use std::rc::Rc;

use gtk::prelude::*;

use super::{
    super::{
        App,
        widgets::{
            Slot, column, copy_text, icon, icon_button, label, line, paragraph, px, set_text, whole_on_hover,
        },
        words,
    },
    facts::{Answer, Facts},
    subject::{Standing, Subject, Warning},
};
use crate::engine::{check, explain::Problem, index::Found, lists::State, store::Reason, weight::Weight};

/// For what nobody knows.
const UNKNOWN: &str = "–";
/// Nobody reads more than this in a pane.
const LONGEST: usize = 1500;

/// A line with a name and what there is to say about it.
struct Fact {
    widget: gtk::Box,
    text: gtk::Label,
}

impl Fact {
    fn new(name: &str) -> Self {
        let widget = line(12.0);
        widget.add_css_class("fact-line");
        let (name, text) = (label(name, &["dim"]), label("", &[]));
        name.set_width_request(px(84.0));
        text.set_hexpand(true);
        whole_on_hover(&text);
        widget.append(&name);
        widget.append(&text);
        Self { widget, text }
    }

    fn show(&self, text: &str) {
        set_text(&self.text, text);
    }
}

pub struct Selected {
    pub widget: gtk::Box,
    app: Rc<App>,
    name: gtk::Label,
    about: gtk::Label,
    links: Slot<Vec<(&'static str, String)>>,
    version: Fact,
    licence: Fact,
    command: Fact,
    size: Fact,
    retry: gtk::Button,
    why: Fact,
    people: Fact,
    warnings: Slot<Vec<Warning>>,
    text: gtk::Label,
}

impl Selected {
    pub fn new(app: &Rc<App>, retry: impl Fn() + 'static) -> Self {
        let widget = column(0.0);
        widget.add_css_class("selected");
        let (name, about) = (label("", &["heading"]), paragraph("", &["dim"]));
        let [version, licence, command, size, why, people] =
            ["version", "licence", "command", "size", "here for", "kept by"].map(Fact::new);
        let (links, warnings) = (Slot::new(), Slot::new());
        let retry = icon_button("refresh", "Ask Nix again", retry);
        retry.add_css_class("small");
        size.widget.append(&retry);
        let text = paragraph("", &["dim", "prose"]);
        text.set_selectable(true);
        text.set_can_focus(false);
        widget.append(&name);
        widget.append(&about);
        widget.append(&links.place);
        for fact in [&version, &licence, &command, &size, &why, &people] {
            widget.append(&fact.widget);
        }
        widget.append(&warnings.place);
        widget.append(&text);
        Self {
            widget,
            app: Rc::clone(app),
            name,
            about,
            links,
            version,
            licence,
            command,
            size,
            retry,
            why,
            people,
            warnings,
            text,
        }
    }

    pub fn show(&self, subject: &Subject, facts: &Facts) {
        let entry = subject.found.as_ref().map(Found::entry);
        let details = facts.details.known();
        set_text(&self.name, &subject.name);
        set_text(&self.about, &about(subject));
        self.about.set_visible(!self.about.text().is_empty());

        let revision = subject.found.as_ref().map(Found::revision).unwrap_or_default();
        let links = [
            ("Web page", entry.as_ref().map(|entry| entry.page.to_string())),
            ("News", details.map(|details| details.changelog.clone())),
            ("Recipe", details.and_then(|details| details.source(revision))),
        ];
        let links = links.into_iter().filter_map(|(name, page)| Some((name, page?)));
        let links = links.filter(|(_, page)| page.starts_with("http")).collect();
        self.links.show(links, |place, links| self.write_links(place, links));

        for fact in [&self.licence, &self.command, &self.size, &self.people] {
            fact.widget.set_visible(entry.is_some());
        }
        self.version.show(&version(subject, facts.weight.known()));
        let soft = |text: Option<String>| match (text, &facts.details) {
            (Some(text), _) if !text.is_empty() => text,
            (None, Answer::Asking) => String::new(),
            _ => UNKNOWN.to_string(),
        };
        let licence = |licence: &str| match entry.as_ref().is_none_or(|entry| entry.is_free) {
            true => licence.to_string(),
            false => format!("not free, {licence}"),
        };
        self.licence.show(&soft(details.map(|details| licence(&details.licence))));
        self.command.show(&soft(details.map(|details| details.program.clone())));
        self.people.show(&soft(details.map(|details| {
            let people = details.maintainers.iter().map(|name| format!("@{name}"));
            people
                .chain(details.teams.iter().map(|name| format!("team {name}")))
                .collect::<Vec<_>>()
                .join(", ")
        })));
        let is_here = subject.version.is_some() && !matches!(subject.standing, Standing::Mine { .. });
        self.why.widget.set_visible(is_here);
        let has_failed = !is_here && matches!(facts.weight, Answer::Failed(_));
        self.retry.set_visible(has_failed);
        if is_here {
            self.size.show(&takes(&facts.reason));
            self.why.show(&why(subject, &facts.reason));
        } else if let Standing::Mine { entry, .. } = &subject.standing {
            self.why.widget.set_visible(true);
            self.why.show(&format!("you, from {}", entry.source));
            self.size.widget.set_visible(false);
        } else {
            self.size.show(&brings(&facts.weight));
        }

        self.warnings.show(subject.warnings(facts), |place, warnings| self.write_warnings(place, warnings));
        set_text(&self.text, &prose(details.map(|details| details.description.as_str()).unwrap_or_default()));
        self.text.set_visible(!self.text.text().is_empty());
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
            whole.add_css_class("warning");
            if warning.is_bad {
                whole.add_css_class("wrong");
            }
            whole.append(&paragraph(&warning.text, &[]));
            if let Some(text) = &warning.line {
                whole.append(&to_copy(&self.app, text));
            }
            place.append(&whole);
        }
    }
}

/// A line for a file of the configuration, with a button that copies it.
pub fn to_copy(app: &Rc<App>, text: &str) -> gtk::Box {
    let row = line(8.0);
    let words = paragraph(text, &["mono"]);
    words.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    words.set_selectable(true);
    words.set_hexpand(true);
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

fn about(subject: &Subject) -> String {
    match (&subject.found, &subject.standing) {
        (Some(found), _) => found.entry().description.into(),
        (None, Standing::Listed { .. } | Standing::Leaving(_)) => {
            "The list of packages knows nothing with this name".into()
        }
        _ => String::new(),
    }
}

/// The version that is here or would come, and the newest one if that is another.
fn version(subject: &Subject, weight: Option<&Weight>) -> String {
    let newest = subject.found.as_ref().map(|found| found.entry().version).unwrap_or_default();
    let now = subject.version.as_deref().or(weight.map(|weight| weight.version.as_str()));
    match (now.filter(|now| !now.is_empty()), &subject.standing) {
        (Some(now), Standing::Mine { news, source, .. }) => match (news, source) {
            (Some(Some(next)), _) => format!("{now}, now there is {next}"),
            (Some(None), _) => format!("{now}, its source has something newer"),
            (None, check::State::Current | check::State::New(_)) => format!("{now}, up to date"),
            (None, check::State::Fixed) => format!("{now}, from one fixed revision"),
            (None, check::State::Failed(_)) => format!("{now}, its source did not answer"),
            (None, check::State::Unknown) => format!("{now}, not checked yet"),
        },
        (Some(now), _) if now != newest && !newest.is_empty() => format!("{now}, {newest} after an update"),
        (Some(now), _) => now.into(),
        (None, _) if newest.is_empty() => UNKNOWN.into(),
        (None, _) => newest.into(),
    }
}

/// How much something needs that is here.
fn takes(reason: &Answer<Reason>) -> String {
    match reason {
        Answer::Asking => String::new(),
        Answer::Known(reason) => match reason.freed {
            Some(freed) => {
                format!("{}, removing it frees {}", words::size(reason.size), words::size(freed))
            }
            None => words::size(reason.size),
        },
        Answer::Nothing | Answer::Failed(_) => UNKNOWN.into(),
    }
}

/// What comes with something that is not here.
fn brings(weight: &Answer<Weight>) -> String {
    let weight = match weight {
        Answer::Asking => return "Nix works it out".into(),
        Answer::Known(weight) => weight,
        Answer::Nothing => return UNKNOWN.into(),
        Answer::Failed(Problem { title, .. }) => return title.clone(),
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

fn why(subject: &Subject, reason: &Answer<Reason>) -> String {
    if let Standing::Listed { line, state: State::Built } = &subject.standing
        && line.is_on
    {
        return format!("you, it is in {}", line.list);
    }
    let way = match reason {
        Answer::Known(reason) => &reason.way,
        Answer::Asking => return String::new(),
        _ => return UNKNOWN.into(),
    };
    let between: Vec<&str> = way.iter().map(String::as_str).filter(|part| *part != "system-path").collect();
    match between.as_slice() {
        [] => UNKNOWN.into(),
        [_] => "your system, it is in the configuration".into(),
        [above @ .., _] => above.join(" › "),
    }
}

/// Descriptions have line breaks and marks as in Markdown. Only paragraphs and lists are kept of that.
fn prose(text: &str) -> String {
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
            prose(text),
            "mpv is a player, based on the MPlayer and mplayer2.\n\nIt has:\n· one\n· two lines"
        );
        assert_eq!(prose(""), "");
        assert_eq!(prose(&"ä".repeat(2000)).chars().count(), LONGEST + 1);
    }

    #[test]
    fn what_comes_with_it() {
        let weight = |download, builds| {
            brings(&Answer::Known(Weight { download, unpacked: 2 * download, builds, ..Weight::default() }))
        };
        assert_eq!(weight(0, 0), "nothing to download, it is on the disk");
        assert_eq!(weight(0, 1), "1 package to build here");
        assert_eq!(weight(84_000_000, 0), "84.0 MB to download, 168.0 MB on the disk");
    }

    #[test]
    fn why_it_is_here() {
        let subject = Subject {
            key: super::super::item::Key::Package("ffmpeg".into()),
            name: "ffmpeg".into(),
            found: None,
            standing: Standing::Free,
            version: Some("8.0".into()),
            question: None,
            is_allowed: true,
            is_twice: false,
        };
        let why = |way: &[&str]| {
            let way = way.iter().map(|part| part.to_string()).collect();
            super::why(&subject, &Answer::Known(Reason { way, size: 1, freed: None }))
        };
        assert_eq!(why(&["system-path", "mpv", "ffmpeg"]), "mpv");
        assert_eq!(why(&["system-path", "ffmpeg"]), "your system, it is in the configuration");
        assert_eq!(why(&["etc", "steam", "ffmpeg"]), "etc › steam");
    }
}
