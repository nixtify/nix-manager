//! The text of a list, for everybody who wants to see what is written for them.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk::{glib, prelude::*};

use super::super::{
    App,
    page::{Page, What},
    widgets::{background, label},
};
use crate::engine::{
    explain::Problem,
    linediff::{Side, compare},
    lists::{self, Change},
};

/// A longer list is cut off. One text with more lines than this takes too long to draw.
const MOST: usize = 2000;

#[derive(Clone, PartialEq)]
struct Question {
    list: String,
    changes: Vec<Change>,
    /// The program whose line is brought into view.
    program: String,
}

pub struct File {
    pub widget: gtk::Label,
    app: Rc<App>,
    question: RefCell<Option<Question>>,
    pub problem: RefCell<Option<Problem>>,
}

impl File {
    pub fn new(app: &Rc<App>) -> Rc<Self> {
        let widget = label("", &["mono"]);
        widget.set_ellipsize(gtk::pango::EllipsizeMode::None);
        widget.set_wrap(true);
        widget.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        widget.set_selectable(true);
        widget.set_valign(gtk::Align::Start);
        Rc::new(Self {
            widget,
            app: Rc::clone(app),
            question: RefCell::default(),
            problem: RefCell::default(),
        })
    }

    /// Reads the list again, because it can be another one by now.
    pub fn show(self: &Rc<Self>, list: &str, changes: Vec<Change>, program: &str, is_new: bool) {
        let question = Question { list: list.into(), changes, program: program.into() };
        if !is_new && self.question.borrow().as_ref() == Some(&question) {
            return;
        }
        let Some(place) = self.app.data.borrow().place.clone() else { return };
        self.question.replace(Some(question.clone()));
        let (own, asked) = (Rc::clone(self), question.clone());
        background(
            move || {
                let file = lists::text(&place, &asked.list, &asked.changes)?;
                Ok(compare(&file.before, &file.after))
            },
            move |lines| {
                if own.question.borrow().as_ref() == Some(&question) {
                    own.write(lines, &question.program);
                }
            },
        );
    }

    fn write(&self, lines: anyhow::Result<Vec<(Side, String)>>, program: &str) {
        let problem = lines.as_ref().err().map(Problem::of);
        if let Ok(lines) = lines {
            let (text, place) = markup(&lines, program);
            if self.widget.label() != text {
                self.widget.set_markup(&text);
                // The new text has its place one picture later.
                let is_laid_out = Cell::new(false);
                self.widget.add_tick_callback(move |widget, _| {
                    if !is_laid_out.replace(widget.height() > 0) || !widget.is_mapped() {
                        return glib::ControlFlow::Continue;
                    }
                    reveal(widget, place);
                    glib::ControlFlow::Break
                });
            }
        }
        if self.problem.replace(problem.clone()) != problem {
            self.app.changed_on(&[Page::Programs], What::PREVIEW);
        }
    }
}

/// The text with its changes marked, and the number of the first line that matters.
fn markup(lines: &[(Side, String)], program: &str) -> (String, usize) {
    let is_own = |line: &str| {
        let name = line.split('=').next().unwrap_or_default();
        line.contains('=') && name.trim().trim_matches('"') == program
    };
    let changed = lines.iter().position(|(side, line)| *side != Side::Both && is_own(line));
    let place = changed.or_else(|| lines.iter().position(|(_, line)| is_own(line))).unwrap_or(0);
    let mark = |(side, line): &(Side, String)| {
        let text = glib::markup_escape_text(line);
        match side {
            Side::Both if is_own(line) => format!("  {text}"),
            Side::Both => format!("<span alpha=\"60%\">  {text}</span>"),
            Side::Added => format!("<b>+ {text}</b>"),
            Side::Removed => format!("<span alpha=\"60%\">− <s>{text}</s></span>"),
        }
    };
    let mut text: Vec<String> = lines.iter().take(MOST).map(mark).collect();
    if lines.len() > MOST {
        text.push(format!("and {} more lines", lines.len() - MOST));
    }
    (text.join("\n"), place)
}

/// Scrolls so that this line is in the middle.
fn reveal(widget: &gtk::Label, line: usize) {
    let Some(scroller) = widget.ancestor(gtk::ScrolledWindow::static_type()) else { return };
    let Ok(scroller) = scroller.downcast::<gtk::ScrolledWindow>() else { return };
    let start = widget.text().split('\n').take(line).map(|line| line.len() + 1).sum::<usize>();
    let place = widget.layout().index_to_pos(start as i32);
    let adjustment = scroller.vadjustment();
    let middle = f64::from(place.y()) / f64::from(gtk::pango::SCALE) - adjustment.page_size() / 2.0;
    adjustment.set_value(middle.max(0.0).round());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changed_line_is_marked() {
        let lines = compare("[Me & you]\nmpv = true\nvlc = true\n", "[Me & you]\nmpv = false\nvlc = true\n");
        let (text, place) = markup(&lines, "mpv");
        assert_eq!(place, 1);
        assert!(text.contains("  [Me &amp; you]") && text.contains("<b>+ mpv = false</b>"));
        assert!(text.contains("− <s>mpv = true</s>"));
        // Not every line with the name in it is about this program.
        assert_eq!(markup(&lines, "vlc").1, 3);
        assert_eq!(markup(&lines, "me").1, 0);
        assert!(gtk::pango::parse_markup(&text, '\0').is_ok());
    }
}
