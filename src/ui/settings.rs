//! All settings on one page. Every change applies and is saved at once.

mod rows;

use std::{cell::Cell, mem::take, rc::Rc};

use gtk::{pango::EllipsizeMode, prelude::*};

use super::{
    App,
    bar::Bar,
    drawings,
    halves::{self, Halves},
    head::Head,
    logo::Logo,
    narrow,
    page::{Living, Page, What},
    pane::Soft,
    style,
    widgets::{column, label, line, paragraph, px, set_class, set_text, text_button},
    words::count,
};
use crate::{
    NAME, TITLE,
    config::{Appearance, Corners, Detail, Emblem, Mistakes, Settings, Side, Size, Style, WindowMode},
    paths,
    theme::{self, Source},
};
use rows::{Field, Group, Rows, Tone, Value, Words, value};

/// How wide the page has to be for two columns.
const TWO: f32 = 980.0;

pub struct SettingsPage {
    app: Rc<App>,
    widget: gtk::Box,
    head: Head,
    /// What is wrong with the file as a whole.
    trouble: gtk::Label,
    rows: Rc<Rows>,
    colors: Rc<Words>,
    connect: Option<gtk::Button>,
    folder: Rc<Field>,
    host: Rc<Field>,
    source: Rc<Field>,
    samples: Samples,
}

/// The preview pictures. They are smaller where there is less room.
#[derive(Default)]
struct Samples {
    logos: Vec<Logo>,
    forms: Vec<gtk::DrawingArea>,
    /// The side of the panel in the pictures of the forms.
    side: Rc<Cell<Side>>,
}

impl SettingsPage {
    pub fn new(app: &Rc<App>) -> Self {
        let (rows, mut samples) = (Rows::new(app), Samples::default());
        let (look, colors, connect) = look(app, &rows, &mut samples);
        let window = window(app, &rows, &mut samples);
        let (configuration, [folder, host, source]) = configuration(&rows);
        let (updates, jobs) = (updates(&rows, &app.settings.borrow()), jobs(&rows, &app.settings.borrow()));

        let panes = Halves::new(TWO);
        panes.add(halves::Side::Left, &look.pane);
        panes.add(halves::Side::Left, &pages(app, &rows).pane);
        panes.add(halves::Side::Right, &window.pane);
        panes.add(halves::Side::Right, &configuration.pane);
        panes.add(halves::Side::Right, &updates.pane);
        panes.add(halves::Side::Right, &jobs.pane);

        let (widget, head) = (column(style::GAP), Head::new());
        widget.add_css_class("page");
        let trouble = paragraph("", &[]);
        trouble.set_visible(false);
        trouble.set_yalign(0.0);
        widget.append(&head.widget);
        widget.append(&trouble);
        widget.append(&Soft::around(&panes));
        widget.append(&foot());
        let app = Rc::clone(app);
        Self { app, widget, head, trouble, rows, colors, connect, folder, host, source, samples }
    }
}

impl Living for SettingsPage {
    fn widget(&self) -> gtk::Widget {
        self.widget.clone().upcast()
    }

    fn update(&self, _: What) {
        let app = &self.app;
        let lasts = if Settings::is_managed() {
            "Changes last until the program ends, because Nix manages the file"
        } else {
            "Changes apply at once"
        };
        self.head.show("Settings", lasts);
        self.show_trouble();

        let source = app.theme.borrow().source;
        let follows_desktop = source == Source::BuiltIn && !theme::has_noctalia();
        let whom = if follows_desktop { "the desktop" } else { "Noctalia" };
        self.colors.set(&format!("Automatic follows {whom}"), Tone::Usual);
        if let Some(connect) = &self.connect {
            let is_connected = source == Source::Template;
            connect.set_sensitive(!is_connected);
            connect.set_label(if is_connected { "Connected" } else { "Connect" });
        }
        self.show_place();
        self.samples.update(app);
        self.rows.update();
    }

    fn bar(&self) -> Bar {
        Bar::default()
    }

    /// Takes back what is typed and not saved.
    fn back(&self) -> bool {
        let is_typing = !take(&mut self.app.choices.borrow_mut().typed).is_empty();
        self.rows.update();
        is_typing
    }

    fn shown(&self, is_shown: bool) {
        // The page says it better.
        if is_shown && let Some(warning) = warning(&self.app.mistakes.borrow()) {
            self.app.forget(|notice| notice.text == warning);
        }
    }
}

impl SettingsPage {
    fn show_trouble(&self) {
        if let Some(text) = trouble(&self.app.mistakes.borrow()) {
            set_text(&self.trouble, &text);
            set_class(&self.trouble, "bad", true);
            self.trouble.set_visible(true);
        } else if self.trouble.has_css_class("bad") {
            // The words keep their room, so that nothing moves under the hand of somebody who has just changed something.
            self.trouble.set_height_request(self.trouble.height());
            set_text(&self.trouble, "Saved. Next to the file is a copy of how it was before");
            set_class(&self.trouble, "bad", false);
            set_class(&self.trouble, "dim", true);
        }
    }

    /// What the program has found with these values.
    fn show_place(&self) {
        let (data, settings) = (self.app.data.borrow(), self.app.settings.borrow());
        let found = data.place.as_ref();
        let folder = found.map(|place| paths::display(&place.folder)).unwrap_or_default();
        self.folder.entry.set_placeholder_text(Some(&folder));
        self.host.entry.set_placeholder_text(found.map(|place| place.host.as_str()));
        self.source.entry.set_placeholder_text(Some(&data.channel(None)));
        let (text, tone) = if !data.is_loaded || found.is_some() {
            ("Where flake.nix is", Tone::Usual)
        } else if settings.configuration.folder.is_empty() {
            ("There is no flake.nix in the usual places. Write down where yours is", Tone::Wrong)
        } else {
            ("There is no flake.nix in this folder", Tone::Wrong)
        };
        self.folder.words.set(text, tone);
    }
}

impl Samples {
    fn update(&self, app: &App) {
        let (logo, form) = if narrow() { (72.0, 66.0) } else { (104.0, 84.0) };
        self.logos.iter().for_each(|picture| picture.set_size_request(-1, px(logo)));
        self.side.set(app.settings.borrow().ui.side);
        for picture in &self.forms {
            picture.set_content_height(px(form));
            picture.queue_draw();
        }
    }
}

/// What somebody has to know who does not look at this page.
pub fn warning(mistakes: &Mistakes) -> Option<String> {
    if let Some(reason) = &mistakes.file {
        return Some(format!("The settings cannot be read: {reason}. Using the defaults for now"));
    }
    (!mistakes.is_empty())
        .then(|| "Something in the file of the settings means nothing. The page Settings says what".into())
}

/// What is wrong with the file as a whole. A wrong value is said at its setting.
fn trouble(mistakes: &Mistakes) -> Option<String> {
    if let Some(reason) = &mistakes.file {
        return Some(format!(
            "The file cannot be read: {reason}. These are the defaults. The first change writes a new file and keeps a \
             copy of this one"
        ));
    }
    let names: Vec<String> = mistakes.unknown.iter().map(|name| format!("“{name}”")).collect();
    match names.as_slice() {
        [] => None,
        [name] => Some(format!("{name} is in the file, but there is no such setting")),
        [names @ .., last] => {
            Some(format!("{} and {last} are in the file, but there are no such settings", names.join(", ")))
        }
    }
}

/// The usual values, and the one that the file says.
fn with_current<T: Copy + PartialEq>(usual: &[T], current: T, name: fn(T) -> String) -> Vec<(String, T)> {
    let other = Some(current).filter(|current| !usual.contains(current));
    usual.iter().copied().chain(other).map(|value| (name(value), value)).collect()
}

fn look(app: &Rc<App>, rows: &Rc<Rows>, samples: &mut Samples) -> (Group, Rc<Words>, Option<gtk::Button>) {
    let look = Group::new(rows, "Look");
    let styles = [("Console", Style::Console), ("Open", Style::Open)];
    let styles = styles.map(|(name, style)| (name, style, drawings::style(style).upcast()));
    look.pictures("Style", value!(ui.style), styles);
    let emblems = [
        ("Letters", Emblem::Letters),
        ("Pixels", Emblem::Pixels),
        ("Triangles", Emblem::Triangles),
        ("Plain", Emblem::Plain),
    ];
    let logos = emblems.map(|(name, emblem)| {
        let logo = Logo::sample(emblem);
        samples.logos.push(logo.clone());
        (name, emblem, logo.upcast())
    });
    look.pictures("Logo", value!(ui.logo), logos);
    let list = [("Automatic", Appearance::Auto), ("Dark", Appearance::Dark), ("Light", Appearance::Light)];
    let colors = look.options("Colors", "", value!(ui.appearance), list);
    let list = [
        ("Automatic", Corners::Auto),
        ("Square", Corners::Square),
        ("Round", Corners::Rounded),
        ("Extra", Corners::Extra),
    ];
    look.options("Corners", "", value!(ui.corners), list);
    let percent = |size: u32| if size == 0 { "Automatic".into() } else { format!("{size}%") };
    let usual = [0, 80, 90, 100, 110, 125, 150, 175, 200];
    let list = with_current(&usual, app.settings.borrow().ui.scale, percent);
    let words = "Automatic follows the height of the monitor";
    look.list("Size of text and controls", words, value!(ui.scale), list);

    let can_connect = theme::has_noctalia() && app.theme.borrow().source != Source::Template;
    let connect = can_connect.then(|| {
        let connecting = Rc::clone(app);
        let connect = text_button("Connect", &[], move || match theme::connect() {
            Ok(()) => connecting.tell("Connected. Noctalia now sends its colors", false),
            Err(error) => connecting.tell(format!("{error:#}"), true),
        });
        let folder = paths::display(&theme::noctalia_dir());
        let words = format!("New colors arrive at once. Puts two files into {folder}");
        look.row("Colors from Noctalia", &words, "", &connect);
        connect
    });
    (look, colors, connect)
}

fn window(app: &Rc<App>, rows: &Rc<Rows>, samples: &mut Samples) -> Group {
    let window = Group::new(rows, "Window");
    let floats = gtk4_layer_shell::is_supported();
    if floats {
        let forms = [
            ("Floating", WindowMode::Overlay),
            ("Window", WindowMode::Window),
            ("Side panel", WindowMode::Panel),
        ];
        let forms = forms.map(|(name, form)| {
            let picture = drawings::form(form, Rc::clone(&samples.side));
            samples.forms.push(picture.clone());
            (name, form, picture.upcast())
        });
        window.pictures("", value!(ui.window), forms);
    }
    // Another form makes a new window, and this page with it.
    if app.settings.borrow().ui.window != WindowMode::Panel || !floats {
        let list = [("Small", Size::Small), ("Medium", Size::Medium), ("Large", Size::Large)];
        window.options("Size of the window", "", value!(ui.size), list);
    }
    if floats {
        let list = [("Left", Side::Left), ("Right", Side::Right)];
        let words = format!("“{NAME} panel” opens it");
        window.options("Side of the panel", &words, value!(ui.side), list);
    } else {
        let words =
            "Floating windows and the side panel need a desktop with layer shell, which this one lacks";
        window.add(&paragraph(words, &["caption", "setting"]));
    }
    window
}

fn configuration(rows: &Rc<Rows>) -> (Group, [Rc<Field>; 3]) {
    let configuration = Group::new(rows, "Configuration");
    let folder = configuration.field("Folder", "", value!(configuration.folder));
    let words = "Its name in nixosConfigurations";
    let host = configuration.field("Computer", words, value!(configuration.host));
    let words = "Where they come from. Empty for the channel of your configuration";
    let source = configuration.field("Programs only for you", words, value!(programs.source));
    let words = "Icons and screenshots, from search.nixos.org";
    configuration.switch("Pictures of programs", words, value!(programs.pictures));
    (configuration, [folder, host, source])
}

/// Pages that not everybody needs.
fn pages(app: &App, rows: &Rc<Rows>) -> Group {
    let pages = Group::new(rows, "Pages");
    let here = Page::ALL.into_iter().filter(|page| app.has_page(*page));
    for (page, words) in here.filter_map(|page| Some((page, page.optional()?))) {
        let is_shown = Value {
            key: "ui.hidden",
            get: Rc::new(move |settings| !settings.ui.hides(page.name())),
            set: Rc::new(move |settings, is_shown| settings.ui.hide(page.name(), !is_shown)),
        };
        pages.switch(page.name(), words, is_shown);
    }
    pages
}

fn updates(rows: &Rc<Rows>, settings: &Settings) -> Group {
    let updates = Group::new(rows, "Updates");
    let words = "When the window opens, at most hourly";
    updates.switch("Check for updates", words, value!(updates.check));
    let words = "Slower, worked out in the background";
    updates.switch("Exact list of packages", words, value!(updates.exact));
    let list = with_current(&[3, 5, 10, 20, 30, 50], settings.generations.keep, |count| count.to_string());
    let words = "What stays when old ones are deleted";
    updates.list("Generations to keep", words, value!(generations.keep), list);
    updates
}

fn jobs(rows: &Rc<Rows>, settings: &Settings) -> Group {
    let jobs = Group::new(rows, "Jobs");
    let list = [("Tidy", Detail::Tidy), ("Detailed", Detail::Detailed)];
    let words = "Detailed adds packages, sizes and network";
    jobs.options("While a job runs", words, value!(jobs.detail), list);
    let days = |days: u32| if days == 0 { "Always".into() } else { count(days as usize, "day") };
    let list = with_current(&[7, 30, 0], settings.jobs.keep, days);
    let words = "The newest ten always stay";
    jobs.options("Keep the history", words, value!(jobs.keep), list);
    jobs.switch("Notify when a job ends", "Also when the window is closed", value!(jobs.notify));
    let words = "And addresses, if they are recognized";
    jobs.switch("Take names out of reports", words, value!(jobs.nameless));
    jobs
}

/// The program and its file, at the lower edge of the window.
fn foot() -> gtk::Box {
    let foot = line(16.0);
    let program = label(&format!("{TITLE} {}", env!("CARGO_PKG_VERSION")), &["caption"]);
    program.set_hexpand(true);
    let file = label(&paths::display(&Settings::path()), &["caption", "mono"]);
    file.set_ellipsize(EllipsizeMode::Start);
    file.set_selectable(true);
    foot.append(&program);
    foot.append(&file);
    foot
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_file_says_can_always_be_chosen() {
        let names = |current| -> Vec<String> {
            with_current(&[7, 30], current, |days| days.to_string())
                .into_iter()
                .map(|(name, _)| name)
                .collect()
        };
        assert_eq!(names(30), ["7", "30"]);
        assert_eq!(names(90), ["7", "30", "90"]);
    }

    #[test]
    fn trouble_is_said_once() {
        let of = |unknown: &[&str]| {
            let unknown = unknown.iter().map(|name| name.to_string()).collect();
            trouble(&Mistakes { unknown, ..Mistakes::default() })
        };
        assert_eq!(of(&[]), None);
        assert_eq!(&*of(&["a"]).unwrap(), "“a” is in the file, but there is no such setting");
        assert_eq!(
            &*of(&["a", "b", "c"]).unwrap(),
            "“a”, “b” and “c” are in the file, but there are no such settings"
        );
    }
}
