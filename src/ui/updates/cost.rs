//! How much there is to get and to do. The guess knows only a part of it.

use std::rc::Rc;

use gtk::prelude::*;

use super::super::{
    App,
    pane::Pane,
    widgets::{Figure, button, icon, label, line, px, set_text, spinner},
    words,
};
use crate::engine::preview::Exact;

/// More packages than this to build take long enough to say so.
const MANY_BUILDS: usize = 5;
/// For a number that nobody knows yet.
const UNKNOWN: &str = "–";

/// Four numbers, and one line about them. It is always equally tall, whatever is known.
pub struct Cost {
    pub pane: Pane,
    figures: [Figure; 4],
    signs: [(gtk::Widget, Sign); 3],
    words: gtk::Label,
    look: gtk::Button,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sign {
    Nothing,
    Working,
    Computer,
    Alert,
}

/// The line below the numbers.
#[derive(Debug, PartialEq, Eq)]
enum Say {
    Text(Sign, &'static str),
    /// Nix can find out more, if somebody wants that.
    Offer,
}

impl Cost {
    pub fn new(app: &Rc<App>) -> Self {
        let grid = gtk::Grid::builder()
            .column_homogeneous(true)
            .column_spacing(px(12.0))
            .row_spacing(px(12.0))
            .build();
        let figures: [Figure; 4] = std::array::from_fn(|_| Figure::new());
        for (at, figure) in figures.iter().enumerate() {
            grid.attach(&figure.widget, at as i32 % 2, at as i32 / 2, 1, 1);
        }
        let say = line(10.0);
        say.add_css_class("takes");
        let signs = [
            (spinner().upcast(), Sign::Working),
            (icon("cpu").upcast(), Sign::Computer),
            (icon("alert").upcast(), Sign::Alert),
        ];
        for (sign, _) in &signs {
            say.append(sign);
        }
        let words = label("", &[]);
        say.append(&words);
        let looking = Rc::clone(app);
        let look = button("search", "Work it out exactly", &["small"], move || looking.look_closer());
        look.set_tooltip_text(Some("Downloads the new sources and asks Nix. Your system stays as it is"));
        look.set_valign(gtk::Align::Center);
        say.append(&look);
        let pane = Pane::new("What it takes");
        pane.add_row(&grid);
        pane.add_row(&say);
        Self { pane, figures, signs, words, look }
    }

    pub fn update(&self, app: &App) {
        let chosen = app.chosen_updates();
        let has_news = {
            let data = app.data.borrow();
            !data.is_loaded || !data.news().is_empty()
        };
        self.pane.set_visible(has_news);
        let preview = app.fitting_preview();
        let count = preview.as_ref().map(|preview| preview.changes.list.len());
        let exact = preview.as_ref().and_then(|preview| preview.exact.as_ref());
        for (figure, (number, name)) in self.figures.iter().zip(numbers(count, exact)) {
            figure.show(&number, name);
        }
        let say = match () {
            () if chosen.is_empty() => Say::Text(Sign::Nothing, "No source is chosen"),
            () if app.is_looking_closer() => Say::Text(Sign::Working, "Nix works out the exact list"),
            () if count.is_none() => Say::Text(Sign::Working, "Finding out which packages change"),
            () if app.busy.problem.borrow().is_some() => Say::Text(Sign::Alert, "This update would not work"),
            () => exact.map_or(Say::Offer, about),
        };
        let (sign, text) = match say {
            Say::Text(sign, text) => (sign, text),
            Say::Offer => (Sign::Nothing, ""),
        };
        set_text(&self.words, text);
        self.words.set_visible(!text.is_empty());
        let built_here = exact.map(|exact| exact.built_here.join(", ")).filter(|names| !names.is_empty());
        self.words.set_tooltip_text(built_here.as_deref());
        for (widget, one) in &self.signs {
            widget.set_visible(*one == sign);
        }
        self.look.set_visible(text.is_empty());
        self.look.set_sensitive(!app.is_working());
    }
}

/// The four numbers with their names. Nobody knows the last three before Nix has worked it out.
fn numbers(count: Option<usize>, exact: Option<&Exact>) -> [(String, &'static str); 4] {
    let unknown = || UNKNOWN.to_string();
    let count_of = |count: usize, one, many| (count.to_string(), if count == 1 { one } else { many });
    let mut changes = count.map_or((unknown(), "packages change"), |count| {
        count_of(count, "package changes", "packages change")
    });
    if exact.is_none() && count.is_some() {
        changes.0 = if count == Some(0) { unknown() } else { format!("about {}", changes.0) };
    }
    let size = |of: fn(&Exact) -> u64| exact.map_or_else(unknown, |exact| words::size(of(exact)));
    let builds = exact.map_or((unknown(), "packages to build"), |exact| {
        count_of(exact.built_here.len(), "package to build", "packages to build")
    });
    [
        changes,
        (size(|exact| exact.download), "to download"),
        (size(|exact| exact.unpacked), "unpacked"),
        builds,
    ]
}

fn about(exact: &Exact) -> Say {
    match exact.built_here.len() {
        0 if exact.download == 0 => Say::Text(Sign::Nothing, "All of it is on this computer already"),
        0 => Say::Text(Sign::Nothing, "Nothing has to be built on this computer"),
        1..MANY_BUILDS => Say::Text(Sign::Computer, "Your computer builds these"),
        _ => Say::Text(Sign::Alert, "Your computer builds these, which can take long"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exact(download: u64, builds: usize) -> Exact {
        let built_here = (0..builds).map(|at| at.to_string()).collect();
        Exact { download, unpacked: download * 3, built_here, ..Exact::default() }
    }

    #[test]
    fn unknown_numbers_are_not_zero() {
        let said = |count, exact: Option<&Exact>| numbers(count, exact).map(|(number, _)| number);
        assert_eq!(said(None, None), ["–", "–", "–", "–"]);
        // The guess knows nothing without Nixpkgs, which does not mean that nothing changes.
        assert_eq!(said(Some(0), None), ["–", "–", "–", "–"]);
        assert_eq!(said(Some(12), None), ["about 12", "–", "–", "–"]);
        assert_eq!(said(Some(12), Some(&exact(2_000_000, 1))), ["12", "2.0 MB", "6.0 MB", "1"]);
        assert_eq!(numbers(Some(1), Some(&exact(0, 1)))[3].1, "package to build");
    }

    #[test]
    fn many_builds_are_worth_a_warning() {
        let sign = |exact: &Exact| match about(exact) {
            Say::Text(sign, _) => sign,
            Say::Offer => panic!("it is known"),
        };
        assert_eq!(sign(&exact(1, 0)), Sign::Nothing);
        assert_eq!(sign(&exact(1, 2)), Sign::Computer);
        assert_eq!(sign(&exact(1, 5)), Sign::Alert);
        assert_ne!(about(&exact(0, 0)), about(&exact(1, 0)));
    }
}
