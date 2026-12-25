//! Files that both sides have changed: which version stays, for each of them and for all at once.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use gtk::prelude::*;

use super::{
    super::{
        App,
        page::What,
        widgets::{clear, column, label, line, paragraph, set_text},
        words,
    },
    known::Choice,
    look::Look,
};
use crate::{
    engine::dots::{Traffic, Winner},
    paths::display,
};

pub struct Questions {
    pub place: gtk::Box,
    app: Rc<App>,
    note: gtk::Label,
    rows: gtk::Box,
    shows: RefCell<Vec<Question>>,
}

/// One row: a file, or all of them.
struct Question {
    /// Nothing for all of them.
    file: Option<PathBuf>,
    /// Keep mine, and take theirs.
    answers: [(Winner, gtk::ToggleButton); 2],
}

impl Questions {
    pub fn new(app: &Rc<App>) -> Self {
        let (place, note, rows) = (column(8.0), paragraph("", &["caption"]), column(4.0));
        place.add_css_class("questions");
        place.append(&note);
        place.append(&rows);
        place.set_visible(false);
        Self { place, app: Rc::clone(app), note, rows, shows: RefCell::default() }
    }

    pub fn show(&self, look: Option<&Look>, traffic: Option<&Traffic>, choice: &Choice, is_working: bool) {
        let all: &[PathBuf] = traffic.map(|traffic| traffic.conflicts.as_slice()).unwrap_or_default();
        let own = |file: &&PathBuf| look.is_some_and(|look| file.starts_with(&look.folder.name));
        let files: Vec<&PathBuf> = all.iter().filter(own).collect();
        self.place.set_visible(!files.is_empty());
        if files.is_empty() {
            return;
        }
        // One answer for everything is only worth its place where there is more than one question.
        let asked: Vec<Option<&PathBuf>> =
            (all.len() > 1).then_some(None).into_iter().chain(files.into_iter().map(Some)).collect();
        let is_same = {
            let shows = self.shows.borrow();
            shows.iter().map(|question| question.file.as_ref()).eq(asked.iter().copied())
        };
        if !is_same {
            clear(&self.rows);
            let questions = asked.into_iter().map(|file| self.ask(file.cloned(), all.len()));
            self.shows.replace(questions.collect());
        }
        let copies = self.app.dots.borrow().place.as_ref().map(|dots| display(&dots.copies));
        let note = "Choose which one stays. Both are kept as copies in";
        set_text(&self.note, &format!("{note} {}", copies.unwrap_or_default()));
        for question in &*self.shows.borrow() {
            for (winner, button) in &question.answers {
                button.set_active(match &question.file {
                    Some(file) => choice.winners.get(file) == Some(winner),
                    None => all.iter().all(|file| choice.winners.get(file) == Some(winner)),
                });
                button.set_sensitive(!is_working);
            }
        }
    }

    fn ask(&self, file: Option<PathBuf>, count: usize) -> Question {
        let row = line(12.0);
        let name = match &file {
            Some(file) => file.iter().skip(1).collect::<PathBuf>().display().to_string(),
            None => format!("All {}", words::count(count, "file")),
        };
        let words = label(&name, &[]);
        words.set_hexpand(true);
        row.append(&words);
        let answers = [(Winner::Mine, "Keep mine"), (Winner::Theirs, "Take theirs")].map(|(winner, text)| {
            let button = gtk::ToggleButton::builder().label(text).build();
            button.update_property(&[gtk::accessible::Property::Label(&format!("{text}, {name}"))]);
            let (app, file) = (Rc::clone(&self.app), file.clone());
            button.connect_clicked(move |button| {
                answer(&app, file.as_ref(), button.is_active().then_some(winner))
            });
            row.append(&button);
            (winner, button)
        });
        self.rows.append(&row);
        Question { file, answers }
    }
}

/// Remembers an answer for one file or for all of them, or forgets it again.
fn answer(app: &Rc<App>, file: Option<&PathBuf>, winner: Option<Winner>) {
    let files: Vec<PathBuf> = match file {
        Some(file) => vec![file.clone()],
        None => {
            let known = app.dots.borrow();
            known.state.as_ref().map(|state| state.traffic.conflicts.clone()).unwrap_or_default()
        }
    };
    {
        let winners = &mut app.choices.borrow_mut().dots.winners;
        for file in files {
            match winner {
                Some(winner) => winners.insert(file, winner),
                None => winners.remove(&file),
            };
        }
    }
    app.dots_changed(What::CHOICE);
}
