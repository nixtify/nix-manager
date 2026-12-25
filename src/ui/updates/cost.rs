//! How much there is to get and to do. The guess knows only how many packages change, the rest is up to Nix.

use std::rc::Rc;

use gtk::prelude::*;

use super::{
    super::{
        App,
        outlook::Outlook,
        pane::Pane,
        widgets::{Figure, Slot, column, icon, label, line, paragraph, px, set_class, set_text, spinner},
        words,
    },
    Act, last_time,
};
use crate::engine::preview::Exact;

/// More packages than this to build take long enough to say so.
const MANY_BUILDS: usize = 5;

/// Four numbers and one line about them. As long as only Nix knows most of them, it says that in their place. It is
/// always equally tall.
pub struct Cost {
    pub pane: Pane,
    app: Rc<App>,
    known: gtk::Stack,
    figures: [Figure; 4],
    guess: Figure,
    text: gtk::Label,
    /// What there is to say or to do about it. It keeps its place when that is nothing.
    below: gtk::Box,
    signs: [(gtk::Widget, Sign); 3],
    line: gtk::Label,
    act: Slot<Option<Act>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sign {
    Nothing,
    Working,
    Computer,
    Alert,
}

/// What it says apart from the numbers.
#[derive(Debug, PartialEq, Eq)]
struct Words {
    /// In the place of the numbers that nobody knows.
    text: String,
    /// The line below.
    sign: Sign,
    line: &'static str,
    act: Option<Act>,
}

impl Cost {
    pub fn new(app: &Rc<App>) -> Self {
        let numbers = gtk::Grid::builder()
            .column_homogeneous(true)
            .column_spacing(px(12.0))
            .row_spacing(px(12.0))
            .build();
        let figures: [Figure; 4] = std::array::from_fn(|_| Figure::new());
        for (at, figure) in figures.iter().enumerate() {
            numbers.attach(&figure.widget, at as i32 % 2, at as i32 / 2, 1, 1);
        }
        let (guessed, guess, text) = (column(8.0), Figure::new(), paragraph("", &["caption"]));
        // However long it is, the pane keeps its height.
        text.set_lines(2);
        text.set_ellipsize(gtk::pango::EllipsizeMode::End);
        guessed.append(&guess.widget);
        guessed.append(&text);
        let known = gtk::Stack::new();
        known.add_named(&guessed, Some("guess"));
        known.add_named(&numbers, Some("numbers"));

        let below = line(10.0);
        below.add_css_class("takes");
        let signs = [
            (spinner().upcast(), Sign::Working),
            (icon("cpu").upcast(), Sign::Computer),
            (icon("alert").upcast(), Sign::Alert),
        ];
        for (sign, _) in &signs {
            below.append(sign);
        }
        let (line, act) = (label("", &[]), Slot::new());
        line.set_hexpand(true);
        below.append(&line);
        act.place.set_valign(gtk::Align::Center);
        below.append(&act.place);
        let pane = Pane::new("What it takes");
        pane.add_row(&known);
        pane.add_row(&below);
        Self { pane, app: Rc::clone(app), known, figures, guess, text, below, signs, line, act }
    }

    pub fn update(&self) {
        let app = &self.app;
        let (has_news, took) = {
            let data = app.data.borrow();
            (!data.is_loaded || !data.news().is_empty(), data.exact_took)
        };
        self.pane.set_visible(has_news);
        let preview = app.fitting_preview();
        let count = preview.as_ref().map_or(0, |preview| preview.changes.list.len());
        let exact = preview.as_ref().and_then(|preview| preview.exact.as_ref());
        match exact {
            Some(exact) => {
                for (figure, (number, name)) in self.figures.iter().zip(numbers(count, exact)) {
                    figure.show(&number, name);
                }
            }
            None => {
                self.guess.widget.set_visible(count > 0);
                self.guess.show(&format!("about {count}"), many(count, "package changes", "packages change"));
            }
        }
        self.known.set_visible_child_name(if exact.is_some() { "numbers" } else { "guess" });
        let words = about(&app.outlook(), exact, took);
        set_text(&self.text, &words.text);
        set_text(&self.line, words.line);
        self.line.set_visible(!words.line.is_empty());
        let built_here = exact.map(|exact| exact.built_here.join(", ")).filter(|names| !names.is_empty());
        self.line.set_tooltip_text(built_here.as_deref());
        for (widget, sign) in &self.signs {
            widget.set_visible(*sign == words.sign);
        }
        set_class(&self.below, "blank", words.line.is_empty() && words.act.is_none());
        self.act.show(words.act, |place, act| {
            if let Some(act) = act {
                place.append(&act.button(app, &["small"]));
            }
        });
    }
}

fn numbers(count: usize, exact: &Exact) -> [(String, &'static str); 4] {
    let builds = exact.built_here.len();
    [
        (count.to_string(), many(count, "package changes", "packages change")),
        (words::size(exact.download), "to download"),
        (words::size(exact.unpacked), "unpacked"),
        (builds.to_string(), many(builds, "package to build", "packages to build")),
    ]
}

fn many(count: usize, one: &'static str, more: &'static str) -> &'static str {
    if count == 1 { one } else { more }
}

fn about(outlook: &Outlook, exact: Option<&Exact>, took: Option<u64>) -> Words {
    let say = |text: String, sign, line, act| Words { text, sign, line, act };
    match (outlook, exact) {
        (Outlook::NothingChosen, _) => {
            say("Tick a source to see what it takes.".into(), Sign::Nothing, "", None)
        }
        (Outlook::Failed(problem), _) => {
            say(problem.title.clone(), Sign::Alert, "Would not work", Some(Act::Again))
        }
        (_, Some(exact)) => {
            let (sign, line) = match exact.built_here.len() {
                0 if exact.download == 0 => (Sign::Nothing, "Everything is here already"),
                // The number above says it.
                0 => (Sign::Nothing, ""),
                1..MANY_BUILDS => (Sign::Computer, "Your computer builds these"),
                _ => (Sign::Alert, "Building these can take long"),
            };
            say(String::new(), sign, line, None)
        }
        (Outlook::Working, _) => {
            let text = format!("Nix works out the download and what to build. {}", last_time(took));
            say(text, Sign::Working, "Working it out", Some(Act::Stop))
        }
        (Outlook::Later, _) => say("Nix can say more when this job is done.".into(), Sign::Nothing, "", None),
        (Outlook::Open, _) => {
            let text = format!("Nix can work out the download and what to build. {}", last_time(took));
            say(text, Sign::Nothing, "", Some(Act::Look))
        }
        (Outlook::Guessing | Outlook::Exact, None) => {
            say(String::new(), Sign::Working, "Finding out which packages change", None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::explain::Problem;

    fn exact(download: u64, builds: usize) -> Exact {
        let built_here = (0..builds).map(|at| at.to_string()).collect();
        Exact { download, unpacked: download * 3, built_here, ..Exact::default() }
    }

    #[test]
    fn the_numbers_of_nix() {
        let said = numbers(12, &exact(2_000_000, 1));
        assert_eq!(said.clone().map(|(number, _)| number), ["12", "2.0 MB", "6.0 MB", "1"]);
        assert_eq!((said[0].1, said[3].1), ("packages change", "package to build"));
    }

    #[test]
    fn many_builds_are_worth_a_warning() {
        let sign = |exact: Exact| about(&Outlook::Exact, Some(&exact), None).sign;
        assert_eq!(sign(exact(1, 0)), Sign::Nothing);
        assert_eq!(sign(exact(1, 2)), Sign::Computer);
        assert_eq!(sign(exact(1, 5)), Sign::Alert);
    }

    #[test]
    fn what_nobody_knows_yet_can_be_asked_for() {
        let act = |outlook: Outlook| about(&outlook, None, Some(22)).act;
        assert_eq!(act(Outlook::Open), Some(Act::Look));
        assert_eq!(act(Outlook::Working), Some(Act::Stop));
        assert_eq!(act(Outlook::Failed(Problem::default())), Some(Act::Again));
        assert_eq!(act(Outlook::Later), None);
        assert!(about(&Outlook::Open, None, Some(22)).text.ends_with("It took 22\u{a0}s the last time."));
    }
}
