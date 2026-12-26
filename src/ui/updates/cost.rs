//! What the chosen update takes: how many packages change, what to download and to build, and how much larger the system
//! gets. The guess knows only the packages, the rest is up to Nix.

use std::{rc::Rc, time::Duration};

use gtk::{Align, pango::EllipsizeMode, prelude::*};

use super::{
    super::{
        App,
        drawings::Lamps,
        outlook::Outlook,
        overview::module::{Headline, is_console},
        pane::Pane,
        widgets::{
            Slot, column, icon, label, line, paragraph, px, separator, set_text, spinner, whole_on_hover,
        },
        words,
    },
    Act, last_time,
};
use crate::engine::preview::{Exact, Preview, Restart};

/// More packages than this to build take long enough to say so, if nobody knows how long.
const MANY_BUILDS: usize = 5;
/// So long can the names of packages be until only their number is said.
const NAMES: usize = 24;

/// The same rows in every state, so that it is always equally tall. As long as only Nix knows what is in the last three,
/// one sentence stands in their place.
pub struct Cost {
    pub pane: Pane,
    app: Rc<App>,
    count: Headline,
    restart: gtk::Label,
    known: gtk::Stack,
    values: [gtk::Label; 3],
    text: gtk::Label,
    /// What comes and what it replaces, one after the other.
    lamps: Lamps,
    aside: gtk::Box,
    signs: [(gtk::Widget, Sign); 2],
    act: Slot<Option<Act>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sign {
    Nothing,
    Working,
    Alert,
}

/// What it says and offers.
#[derive(Debug, PartialEq)]
struct Story {
    large: String,
    rest: &'static str,
    restart: String,
    /// To download, to build and on the disk, or a sentence in place of them.
    facts: Result<[String; 3], String>,
    sign: Sign,
    act: Option<Act>,
}

impl Cost {
    pub fn new(app: &Rc<App>) -> Self {
        let whole = column(8.0);
        whole.set_margin_top(px(4.0));
        whole.set_margin_bottom(px(12.0));
        let (count, restart) = (Headline::new(), value());
        whole.append(&count.widget);
        let first = line(16.0);
        let widths = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
        let name = |text: &str| {
            let name = label(text, &["fact", mono()]);
            name.set_ellipsize(EllipsizeMode::None);
            widths.add_widget(&name);
            name
        };
        first.append(&name("Restart"));
        first.append(&restart);
        whole.append(&first);
        whole.append(&separator());

        let (rest, names, facts) = (line(16.0), column(6.0), column(6.0));
        ["Download", "To build", "On the disk"].iter().for_each(|text| names.append(&name(text)));
        let values = [value(), value(), value()];
        values.iter().for_each(|value| facts.append(value));
        let text = paragraph("", &[mono(), "dim"]);
        text.set_lines(3);
        text.set_ellipsize(EllipsizeMode::End);
        text.set_valign(Align::Start);
        whole_on_hover(&text);
        let known = gtk::Stack::builder().hexpand(true).build();
        known.add_named(&text, Some("text"));
        known.add_named(&facts, Some("facts"));
        rest.append(&names);
        rest.append(&known);
        whole.append(&rest);
        let lamps = Lamps::new();
        lamps.area.set_margin_top(px(4.0));
        whole.append(&lamps.area);

        let (aside, act) = (line(8.0), Slot::new());
        let signs = [(spinner().upcast(), Sign::Working), (icon("alert").upcast(), Sign::Alert)];
        signs.iter().for_each(|(sign, _): &(gtk::Widget, _)| aside.append(sign));
        aside.append(&act.place);
        let pane = Pane::new("What it takes");
        pane.set_aside(&aside);
        pane.add_row(&whole);
        Self { pane, app: Rc::clone(app), count, restart, known, values, text, lamps, aside, signs, act }
    }

    pub fn update(&self) {
        let app = &self.app;
        let (is_loaded, has_news, took) = {
            let data = app.data.borrow();
            (data.is_loaded, !data.news().is_empty(), data.exact_took)
        };
        self.pane.set_visible(has_news || !is_loaded);
        // Before anything is read, it is not known either what is chosen.
        let outlook = if is_loaded { app.outlook() } else { Outlook::Guessing };
        let preview = app.fitting_preview();
        let exact = preview.as_ref().and_then(|preview| preview.exact.as_ref());
        let Story { large, rest, restart, facts, sign, act } = story(&outlook, preview.as_deref(), took);
        self.count.show(&large, rest);
        set_text(&self.restart, &restart);
        self.known.set_visible_child_name(if facts.is_ok() { "facts" } else { "text" });
        match facts {
            Ok(facts) => self.values.iter().zip(&facts).for_each(|(value, text)| {
                set_text(value, text);
            }),
            Err(text) => {
                set_text(&self.text, &text);
            }
        }
        let builds = exact.map(builds_in_full).filter(|text| !text.is_empty());
        self.values[1].set_tooltip_text(builds.as_deref());
        match exact.and_then(old_part) {
            Some(part) => self.lamps.hollow(part),
            None => self.lamps.fill(0.0),
        }
        for (widget, own) in &self.signs {
            widget.set_visible(*own == sign);
        }
        self.aside.set_visible(sign != Sign::Nothing || act.is_some());
        self.act.show(act, |place, act| {
            if let Some(act) = act {
                place.append(&act.button(app, &["small"]));
            }
        });
    }
}

fn mono() -> &'static str {
    if is_console() { "mono" } else { "version" }
}

fn value() -> gtk::Label {
    let value = label("", &[mono()]);
    value.set_hexpand(true);
    whole_on_hover(&value);
    value
}

fn story(outlook: &Outlook, preview: Option<&Preview>, took: Option<u64>) -> Story {
    let exact = preview.and_then(|preview| preview.exact.as_ref());
    let count = preview.map_or(0, |preview| preview.changes.list.len());
    let (large, rest) = match outlook {
        Outlook::NothingChosen => ("Nothing".into(), "is chosen"),
        _ if exact.is_some() => (words::thousands(count), packages(count)),
        _ if count > 0 => (format!("about {}", words::thousands(count)), packages(count)),
        Outlook::Guessing | Outlook::Working => ("Finding out".into(), "which packages change"),
        _ => ("Not known yet".into(), "which packages change"),
    };
    let restart = match preview.and_then(|preview| preview.restart.as_ref()) {
        _ if *outlook == Outlook::NothingChosen => String::new(),
        // There are many kernels in the list that the guess is from.
        Some(Restart::Kernel(_)) if exact.is_none() => "probably, for a new kernel".into(),
        Some(Restart::Kernel(version)) => format!("for Linux {version}"),
        Some(Restart::Start) => "to complete it".into(),
        Some(Restart::Nothing) => "probably not".into(),
        None => "not known yet".into(),
    };
    let (facts, sign, act) = match (outlook, exact) {
        (Outlook::NothingChosen, _) => {
            (Err("Tick a source to see what it takes.".into()), Sign::Nothing, None)
        }
        (Outlook::Failed(problem), _) => {
            (Err(format!("Would not work. {}", problem.title)), Sign::Alert, Some(Act::Again))
        }
        (_, Some(exact)) => (Ok([download(exact), builds(exact), disk(exact)]), Sign::Nothing, None),
        (Outlook::Working, _) => {
            (Err(format!("Nix is working this out. {}", last_time(took))), Sign::Working, Some(Act::Stop))
        }
        (Outlook::Later, _) => (Err("Nix can say more when this job is done.".into()), Sign::Nothing, None),
        (Outlook::Open, _) => {
            (Err(format!("Nix can work this out. {}", last_time(took))), Sign::Nothing, Some(Act::Look))
        }
        (Outlook::Guessing | Outlook::Exact, None) => (Err(String::new()), Sign::Working, None),
    };
    Story { large, rest, restart, facts, sign, act }
}

fn packages(count: usize) -> &'static str {
    if count == 1 { "package changes" } else { "packages change" }
}

fn download(exact: &Exact) -> String {
    if exact.download == 0 { "nothing, all of it is here".into() } else { words::size(exact.download) }
}

/// "linux and nvidia-x11, about 12 min"
fn builds(exact: &Exact) -> String {
    let names = exact.built_here.join(", ");
    let what = match exact.built_here.len() {
        0 => return "nothing".into(),
        count if names.chars().count() > NAMES => words::count(count, "package"),
        _ => names,
    };
    let known: Duration = exact.took.values().sum();
    let is_short = known.as_secs() < 60;
    let time = match exact.built_here.len() - exact.took.len() {
        0 if is_short => "under a minute".into(),
        0 => format!("about {}", words::span(known.as_secs() as i64)),
        // Nobody has built the others here yet.
        _ if !is_short => format!("more than {}", words::span(known.as_secs() as i64)),
        unknown if unknown >= MANY_BUILDS => "can take long".into(),
        _ => return what,
    };
    format!("{what}, {time}")
}

/// Every package with the time that it took.
fn builds_in_full(exact: &Exact) -> String {
    let lines = exact.built_here.iter().map(|name| match exact.took.get(name) {
        Some(took) => format!("{name}, {} the last time", words::took(*took)),
        None => format!("{name}, not built here before"),
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// "+3.4 GB, +212 MB after a clean up". What is replaced stays as long as an older system needs it.
fn disk(exact: &Exact) -> String {
    let growth = words::growth(exact.unpacked as i64);
    if growth.is_empty() {
        return "about the same".into();
    }
    // What is only needed to build something comes as well.
    let word = if exact.built_here.is_empty() { "" } else { "up to " };
    let now = format!("{word}{growth}");
    let later = words::growth(exact.unpacked as i64 - exact.replaced as i64);
    match (exact.replaced, later.is_empty()) {
        (0, _) => now,
        (_, true) => format!("{now}, about the same after a clean up"),
        _ => format!("{now}, {later} after a clean up"),
    }
}

/// How much of all that comes and goes is what goes.
fn old_part(exact: &Exact) -> Option<f64> {
    let whole = exact.unpacked + exact.replaced;
    (exact.unpacked > 0).then(|| exact.replaced as f64 / whole as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::explain::Problem;

    fn exact(names: &[&str], took: &[(&str, u64)]) -> Exact {
        Exact {
            download: 512_000_000,
            unpacked: 3_400_000_000,
            replaced: 3_200_000_000,
            built_here: names.iter().map(|name| (*name).into()).collect(),
            took: took.iter().map(|(name, time)| ((*name).into(), Duration::from_secs(*time))).collect(),
            ..Exact::default()
        }
    }

    #[test]
    fn how_long_the_builds_take() {
        let say = |names: &[&str], took: &[(&str, u64)]| builds(&exact(names, took));
        assert_eq!(say(&[], &[]), "nothing");
        assert_eq!(say(&["linux", "mango"], &[("linux", 700), ("mango", 40)]), "linux, mango, about 12 min");
        assert_eq!(say(&["linux", "mango"], &[("linux", 700)]), "linux, mango, more than 11 min");
        assert_eq!(say(&["mango"], &[("mango", 40)]), "mango, under a minute");
        assert_eq!(say(&["mango"], &[]), "mango");
        assert_eq!(
            say(&["one", "two", "three", "four", "five", "a-long-name"], &[]),
            "6 packages, can take long"
        );
    }

    #[test]
    fn how_much_larger_the_system_gets() {
        assert_eq!(disk(&exact(&[], &[])), "+3.4 GB, +200.0 MB after a clean up");
        assert_eq!(disk(&exact(&["mango"], &[])), "up to +3.4 GB, +200.0 MB after a clean up");
        let smaller = Exact { unpacked: 3_000_000_000, ..exact(&[], &[]) };
        assert_eq!(disk(&smaller), "+3.0 GB, −200.0 MB after a clean up");
        assert_eq!(disk(&Exact { replaced: 0, ..exact(&[], &[]) }), "+3.4 GB");
        assert_eq!(disk(&Exact::default()), "about the same");
        assert_eq!(old_part(&Exact::default()), None);
    }

    #[test]
    fn what_nobody_knows_yet_can_be_asked_for() {
        let guess = Preview { restart: Some(Restart::Kernel("7.2.4".into())), ..Preview::default() };
        let act = |outlook: Outlook| story(&outlook, Some(&guess), Some(22)).act;
        assert_eq!(act(Outlook::Open), Some(Act::Look));
        assert_eq!(act(Outlook::Working), Some(Act::Stop));
        assert_eq!(act(Outlook::Failed(Problem::default())), Some(Act::Again));
        assert_eq!(act(Outlook::Later), None);
        let open = story(&Outlook::Open, Some(&guess), Some(22));
        assert_eq!(open.restart, "probably, for a new kernel");
        let known = Preview { exact: Some(Exact::default()), ..guess.clone() };
        assert_eq!(story(&Outlook::Exact, Some(&known), None).restart, "for Linux 7.2.4");
        assert!(open.facts.unwrap_err().ends_with("It took 22\u{a0}s the last time."));
        assert_eq!(story(&Outlook::NothingChosen, None, None).restart, "");
    }

    #[test]
    fn what_nix_said_stands_in_every_row() {
        let known =
            Preview { exact: Some(exact(&[], &[])), restart: Some(Restart::Nothing), ..Preview::default() };
        let story = story(&Outlook::Exact, Some(&known), None);
        assert_eq!(story.facts.unwrap()[..2], ["512.0 MB".to_string(), "nothing".into()]);
        assert_eq!((story.restart.as_str(), story.act, story.sign), ("probably not", None, Sign::Nothing));
    }
}
