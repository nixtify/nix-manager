//! The chosen folder: how it stands and what can be done with it, and below that what has changed or what is in it.

use std::{cell::RefCell, rc::Rc};

use gtk::{Align, pango::EllipsizeMode, prelude::*};

use super::{
    super::{
        App,
        list::{List, Row},
        page::What,
        pane::Pane,
        widgets::{Slot, column, empty, label, line, paragraph, set_text, text_button, waiting},
        words,
    },
    MOMENT,
    known::Known,
    look::Look,
    offer::{Deed, Offer, offer},
    paper::Paper,
    questions::Questions,
    who,
};
use crate::{
    engine::{
        dots::{File, Order, Standing},
        explain::Problem,
        history::Task,
        login::Invitation,
    },
    paths::display,
};

/// Letters of "999.9 MB".
const SIZE: i32 = 8;

/// What stands in place of a folder.
#[derive(Clone, Debug, PartialEq)]
enum Reason {
    Reading,
    /// Nobody has chosen a folder, and there is something more important.
    Trouble(Problem),
    NoCode,
    Code(Invitation),
    NothingChosen,
    NothingInIt,
    NothingBack,
    /// It is not here yet, or not any more.
    Nowhere,
}

pub struct FolderPane {
    pub pane: Pane,
    app: Rc<App>,
    path: gtk::Label,
    offer: Slot<Option<Offer>>,
    questions: Questions,
    paper: Paper,
    files: List<FileRow>,
    /// The places of the two above in the pane.
    contents: [gtk::Widget; 2],
    shows: RefCell<Vec<File>>,
    reason: RefCell<Option<Reason>>,
}

impl FolderPane {
    pub fn new(app: &Rc<App>) -> Self {
        let (pane, path) = (Pane::new("Folder"), label("", &["caption"]));
        pane.set_aside(&path);
        let (offer, questions) = (Slot::new(), Questions::new(app));
        pane.add_row(&offer.place);
        pane.add_row(&questions.place);
        let paper = Paper::new();
        let files = {
            let app = Rc::clone(app);
            List::new(200.0, 1, move || FileRow::new(Rc::clone(&app)))
        };
        let contents = [pane.add_content(&paper.view), pane.add_content(&files.widget)];
        pane.turn_to(&contents[0]);
        let (app, shows, reason) = (Rc::clone(app), RefCell::default(), RefCell::default());
        Self { pane, app, path, offer, questions, paper, files, contents, shows, reason }
    }

    pub fn update(&self, what: What) {
        if what.has(What::LOOK) {
            self.paper.dye();
        }
        let known = self.app.dots.borrow();
        let reason = self.instead(&known);
        // A folder without anything in it still says how it stands.
        let look = known.look.as_ref().filter(|_| reason.as_ref().is_none_or(Reason::is_about_folder));
        let name = look.map(|look| look.folder.name.to_string_lossy());
        self.pane.set_title(name.as_deref().unwrap_or("Dots"));
        let config = crate::paths::config_home();
        let is_here = |look: &&Look| !matches!(look.folder.standing, Standing::Unused | Standing::Coming);
        let path = look.filter(is_here).map(|look| display(&config.join(&look.folder.name)));
        self.path.set_visible(path.is_some());
        set_text(&self.path, &path.unwrap_or_default());

        let choices = self.app.choices.borrow();
        let offered = look
            .zip(known.place.as_ref())
            .map(|(look, dots)| offer(look, &dots.computer, &dots.copies, self.app.is_working()));
        self.offer.show(offered, |place, offer| {
            if let Some(offer) = offer {
                write_offer(&self.app, place, offer);
            }
        });
        let torn = known.state.as_ref().filter(|_| look.is_some_and(|look| look.version.is_none()));
        self.questions.show(look, torn.map(|state| &state.traffic), &choices.dots, self.app.is_working());
        if let Some(look) = look {
            self.pane.turn_to(&self.contents[usize::from(look.sheets.is_empty())]);
            self.paper.show(&look.sheets, look.rest);
            if *self.shows.borrow() != look.files.list {
                self.shows.replace(look.files.list.clone());
                self.files.set(look.files.list.clone());
            }
        }
        if *self.reason.borrow() != reason {
            self.pane.say(reason.as_ref().map(words_of).as_ref());
            self.reason.replace(reason);
        }
    }

    /// What is more important than the folder, or why there is nothing to see of it.
    fn instead(&self, known: &Known) -> Option<Reason> {
        let is_signing_in = self.app.job.borrow().as_ref().is_some_and(|job| job.task == Task::SignIn);
        if is_signing_in {
            return Some(known.invitation.clone().map_or(Reason::NoCode, Reason::Code));
        }
        let choices = self.app.choices.borrow();
        let Some(look) = &known.look else {
            let trouble = known.refusal.as_ref().filter(|refusal| refusal.needs_login);
            return Some(match (trouble, &known.state) {
                _ if choices.dots.folder.is_some() => Reason::Reading,
                (Some(refusal), _) => Reason::Trouble(refusal.problem.clone()),
                (None, Some(_)) => Reason::NothingChosen,
                (None, None) => Reason::Reading,
            });
        };
        let is_empty = look.sheets.is_empty() && look.files.list.is_empty();
        match (&look.folder.standing, &look.version) {
            _ if look.problem.is_some() && look.sheets.is_empty() => {
                look.problem.clone().map(Reason::Trouble)
            }
            (_, Some(_)) if look.sheets.is_empty() => Some(Reason::NothingBack),
            (Standing::Gone | Standing::Coming, None) if is_empty => Some(Reason::Nowhere),
            (_, None) if is_empty => Some(Reason::NothingInIt),
            _ => None,
        }
    }
}

impl Reason {
    fn is_about_folder(&self) -> bool {
        matches!(self, Self::NothingInIt | Self::NothingBack | Self::Nowhere | Self::Trouble(_))
    }
}

fn words_of(reason: &Reason) -> gtk::Widget {
    let quiet = |title: &str, text: &str| empty("folder", title, text).upcast();
    match reason {
        Reason::Reading => waiting("Reading the folder").upcast(),
        Reason::Trouble(problem) => empty("link", &problem.title, &problem.text()).upcast(),
        Reason::NoCode => waiting("Asking GitHub for a code").upcast(),
        Reason::Code(invitation) => code(invitation),
        Reason::NothingChosen => quiet("No folder is chosen", "Choose one to see what is in it."),
        Reason::NothingInIt => quiet("Nothing is in it", "This folder has no files."),
        Reason::NothingBack => quiet("Nothing would change", "The folder is the same as then."),
        Reason::Nowhere => quiet("Nothing to see here", "An earlier version has its files."),
    }
}

/// What somebody has to enter, so large that it can be read from another device.
fn code(invitation: &Invitation) -> gtk::Widget {
    let whole = column(16.0);
    whole.set_halign(Align::Center);
    let code = label(&invitation.code, &["title", "large"]);
    code.set_selectable(true);
    code.set_xalign(0.5);
    code.set_ellipsize(EllipsizeMode::None);
    let address = invitation.address.trim_start_matches("https://");
    whole.append(&centered(&format!("Enter this on {address}")));
    whole.append(&code);
    whole.append(&waiting("Waiting for GitHub"));
    whole.upcast()
}

fn centered(text: &str) -> gtk::Label {
    let words = paragraph(text, &["dim"]);
    words.set_xalign(0.5);
    words.set_justify(gtk::Justification::Center);
    words
}

/// How the folder stands on the left, and what can be done with it on the right.
fn write_offer(app: &Rc<App>, place: &gtk::Box, offer: &Offer) {
    let (whole, first) = (column(2.0), line(8.0));
    whole.add_css_class("offer");
    let title = paragraph(&offer.title, &[]);
    title.set_hexpand(true);
    title.set_valign(Align::Center);
    first.append(&title);
    for deed in &offer.deeds {
        let (doing, own) = (Rc::clone(app), deed.clone());
        let button = text_button(deed.text(), &[], move || act(&doing, &own));
        button.set_valign(Align::Center);
        button.set_sensitive(offer.hurdle.is_none());
        button.set_tooltip_text(Some(offer.hurdle.unwrap_or(deed.hint())));
        first.append(&button);
    }
    whole.append(&first);
    whole.append(&paragraph(&offer.text, &["caption"]));
    for (warning, is_bad) in &offer.warnings {
        whole.append(&paragraph(warning, if *is_bad { &["caption", "bad"] } else { &["caption", "accent"] }));
    }
    place.append(&whole);
}

fn act(app: &Rc<App>, deed: &Deed) {
    match deed.clone() {
        Deed::TakeIn { name, cautions, replaces } => app.take_in(name, &cautions, replaces),
        Deed::Use { name } => app.obey(Order::Link { name }),
        Deed::LeaveOut { name } => app.leave_out(name),
        Deed::TakeBack { name, commit } => app.obey(Order::TakeBack { path: name, commit }),
        Deed::Stay { name } => app.choose_dots(Some(name), None),
    }
}

struct FileRow {
    app: Rc<App>,
    widget: gtk::Box,
    name: gtk::Label,
    who: gtk::Label,
    when: gtk::Label,
    size: gtk::Label,
}

impl FileRow {
    fn new(app: Rc<App>) -> Self {
        let widget = line(16.0);
        widget.add_css_class("folder");
        let name = label("", &[]);
        let [who, when, size] = [(); 3].map(|()| label("", &["caption", "version"]));
        name.set_hexpand(true);
        name.set_ellipsize(EllipsizeMode::Middle);
        for (part, width) in [(&when, MOMENT), (&size, SIZE)] {
            part.set_ellipsize(EllipsizeMode::None);
            part.set_width_chars(width);
        }
        size.set_xalign(1.0);
        for part in [&name, &who, &when, &size] {
            widget.append(part);
        }
        Self { app, widget, name, who, when, size }
    }
}

impl Row for FileRow {
    type Of = File;

    fn key(of: &File) -> &str {
        // Two names that are no text and look the same are too rare to matter for a list that only shows them.
        of.path.to_str().unwrap_or("?")
    }

    fn widget(&self) -> gtk::Widget {
        self.widget.clone().upcast()
    }

    fn show(&self, of: &File) {
        let known = self.app.dots.borrow();
        let own = known.place.as_ref().map_or("", |dots| &dots.computer);
        set_text(&self.name, &of.path.display().to_string());
        let who = of.by.as_ref().map_or(String::new(), |commit| who(commit, own));
        set_text(&self.who, if of.is_ignored { "ignored by Git" } else { &who });
        set_text(&self.when, &words::moment(of.time));
        set_text(&self.size, &words::size(of.bytes));
    }
}
