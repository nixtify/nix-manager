//! The interface: one process that keeps working while its window is closed.

mod activity;
mod data;
mod diff;
mod drawings;
#[cfg(debug_assertions)]
mod film;
mod generations;
mod jobs;
mod logo;
mod mosaic;
mod motion;
mod overview;
mod programs;
mod pulse;
mod rail;
mod settings;
mod sheets;
mod stage;
mod storage;
mod style;
mod system;
mod ticker;
mod updates;
mod verses;
mod widgets;
mod window;
mod words;

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::{BTreeMap, BTreeSet},
    process::ExitCode,
    rc::Rc,
    time::Duration,
};

use gtk::{gdk, gio, glib, prelude::*};
use signal_hook::{
    consts::{SIGINT, SIGTERM},
    iterator::Signals,
};

use crate::{
    ID, NAME,
    config::{Emblem, Settings, Style, Ui, WindowMode},
    engine::{explain::Problem, preview::Preview, status, status::Status, store::Kind, switches::Values},
    theme::{self, Palette, Theme},
    util::Cancel,
};
use data::{Data, Slow};

/// Smallest size of the window at 100%. Large monitors get a larger one, see `window_size`.
const SIZE: (f32, f32) = (980.0, 640.0);

thread_local! {
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
    static NARROW: Cell<bool> = const { Cell::new(false) };
    static WIDE: Cell<bool> = const { Cell::new(false) };
    static LOOK: RefCell<Option<Rc<Look>>> = const { RefCell::new(None) };
}

/// The interface size that widgets are being built for.
pub fn scale() -> f32 {
    SCALE.get()
}

/// Whether pages have too little room for a setting and its control side by side.
pub fn narrow() -> bool {
    NARROW.get()
}

/// Whether lists have room for one more column than usual.
pub fn wide() -> bool {
    WIDE.get()
}

/// What drawings need to know, because the style sheet does not reach them.
pub struct Look {
    pub palette: Palette,
    /// 0 is square, 1 is round.
    pub corners: f32,
    pub animations: bool,
    /// What the logo is made of.
    pub emblem: Emblem,
    pub style: Style,
}

pub fn look() -> Rc<Look> {
    LOOK.with_borrow(|look| look.clone().expect("the style is applied before the first window"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Overview,
    Updates,
    Generations,
    Storage,
    Programs,
    System,
    /// Only there while something is going on, or waits for an answer.
    Activity,
    Settings,
}

impl Page {
    pub const ALL: [Self; 8] = [
        Self::Overview,
        Self::Updates,
        Self::Generations,
        Self::Storage,
        Self::Programs,
        Self::System,
        Self::Activity,
        Self::Settings,
    ];

    /// These two stand at the end of the navigation, so that nothing else moves when one comes and goes.
    fn is_last(self) -> bool {
        matches!(self, Self::Activity | Self::Settings)
    }

    fn named(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|page| page.name().eq_ignore_ascii_case(word))
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Updates => "Updates",
            Self::Generations => "Generations",
            Self::Storage => "Storage",
            Self::Programs => "Programs",
            Self::System => "System",
            Self::Settings => "Settings",
            Self::Activity => "Activity",
        }
    }

    fn symbol(self) -> &'static str {
        match self {
            Self::Overview => "home",
            Self::Updates => "refresh",
            Self::Generations => "layers",
            Self::Storage => "drive",
            Self::Programs => "box",
            Self::System => "switches",
            Self::Settings => "settings",
            Self::Activity => "flake",
        }
    }

    /// Writes the whole page anew from the data. Pages never keep a state of their own.
    fn fill(self) -> fn(&Rc<App>, &gtk::Box) {
        match self {
            Self::Overview => overview::fill,
            Self::Updates => updates::fill,
            Self::Generations => generations::fill,
            Self::Storage => storage::fill,
            Self::Programs => programs::fill,
            Self::System => system::fill,
            Self::Settings => settings::fill,
            Self::Activity => activity::fill,
        }
    }
}

/// What the last job or action had to say.
#[derive(Clone)]
pub struct Notice {
    pub text: String,
    pub bad: bool,
}

impl<T: Into<String>> From<T> for Notice {
    fn from(text: T) -> Self {
        Self { text: text.into(), bad: false }
    }
}

/// What somebody has chosen and not used yet. It stays while the window is closed for a moment.
#[derive(Default)]
struct Choices {
    /// Sources that the next update leaves out.
    left_out: BTreeSet<String>,
    /// Generations to delete.
    marked: BTreeSet<u32>,
    /// The generation whose changes are shown, with these changes once they are known.
    opened: Option<u32>,
    /// Switches that are not in the file yet.
    draft: Values,
    /// What is typed into the search for programs.
    query: String,
    shows_all: bool,
    /// The only kind of change that is shown.
    filter: Option<Kind>,
    /// What is typed to find a package among the changes, and the title of the list that this is for.
    sought: (String, String),
    /// The source whose news are shown.
    source: Option<String>,
}

/// Work that goes on by itself and shows in one place only.
#[derive(Default)]
struct Busy {
    checking: Cell<bool>,
    weighing: Cell<bool>,
    loading: Cell<bool>,
    /// Something has changed since the reading began.
    load_again: Cell<bool>,
    comparing: Cell<bool>,
    /// The search for the exact list of packages.
    ahead: RefCell<Option<Cancel>>,
    /// Why it found nothing.
    problem: RefCell<Option<Problem>>,
}

pub struct App {
    gtk: gtk::Application,
    provider: gtk::CssProvider,
    settings: RefCell<Settings>,
    theme: RefCell<Theme>,
    data: RefCell<Data>,
    slow: RefCell<Slow>,
    preview: RefCell<Option<Preview>>,
    choices: RefCell<Choices>,
    busy: Busy,
    differences: RefCell<BTreeMap<u32, generations::Difference>>,
    /// What happened in the sources that somebody looked at, by name and newest revision.
    ways: RefCell<BTreeMap<(String, String), updates::Way>>,
    job: RefCell<Option<jobs::Job>>,
    /// The last job that did not work, until somebody closes it.
    finished: RefCell<Option<jobs::Finished>>,
    unseen: RefCell<Option<jobs::Unseen>>,
    notice: RefCell<Option<Notice>>,
    view: RefCell<Option<window::View>>,
    /// The size of the monitor that the window was on last.
    screen: Cell<Option<(i32, i32)>>,
    /// The form that somebody asked for when starting the program. It wins over the settings until the window closes.
    wanted: Cell<Option<WindowMode>>,
    activity: RefCell<Option<activity::Parts>>,
    /// The new system that has already come in on its page.
    presented: Cell<i64>,
    search: OnceCell<programs::Search>,
    overview: RefCell<Option<Rc<overview::Scene>>>,
    page: Cell<Page>,
    monitors: RefCell<Vec<gio::FileMonitor>>,
    reload_pending: Cell<bool>,
    quitting: Cell<bool>,
    /// The session ends, and nobody decided that a job has to stop.
    is_shut_down: Cell<bool>,
    /// The page is brought in line as soon as the mouse is up.
    waits: Cell<bool>,
}

/// What the words behind the name of the program ask for.
#[derive(Debug, PartialEq)]
enum Command {
    Open {
        as_panel: bool,
        page: Option<Page>,
    },
    /// Prints what is known, after asking all sources if `is_new` is set.
    Status {
        is_new: bool,
    },
    /// Waits for what the desktop asks for, see the service file in `data/`.
    Service,
    Version,
    Help,
}

impl Command {
    fn parse(words: &[String]) -> Result<Self, String> {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let (as_panel, words) = match words.as_slice() {
            ["panel", rest @ ..] => (true, rest),
            all => (false, all),
        };
        match words {
            [] => Ok(Self::Open { as_panel, page: None }),
            // It never had another form, but some try it anyway.
            ["status"] | ["status", "--json"] if !as_panel => Ok(Self::Status { is_new: false }),
            ["check"] if !as_panel => Ok(Self::Status { is_new: true }),
            ["--gapplication-service"] if !as_panel => Ok(Self::Service),
            ["--version"] if !as_panel => Ok(Self::Version),
            ["--help" | "-h"] => Ok(Self::Help),
            [word] => match Page::named(word) {
                Some(page) => Ok(Self::Open { as_panel, page: Some(page) }),
                None => Err(format!("There is no page or command “{word}”")),
            },
            _ => Err(format!("“{}” is too much", words.join(" "))),
        }
    }
}

fn help() -> String {
    let pages = Page::ALL.map(|page| page.name().to_lowercase()).join(", ");
    format!(
        "{NAME} [PAGE]        Open the window\n\
         {NAME} panel [PAGE]  Open the side panel, or close it\n\
         {NAME} status        Print what is known as JSON, without asking anybody\n\
         {NAME} check         Look for updates, then print the same\n\n\
         Pages: {pages}"
    )
}

pub fn run() -> ExitCode {
    // Here and not in the program that already runs, so that the answer reaches the right terminal.
    let words: Vec<String> = std::env::args().skip(1).collect();
    match Command::parse(&words) {
        Ok(Command::Open { .. } | Command::Service) => {}
        Ok(Command::Status { is_new }) => {
            let settings = Settings::load().unwrap_or_default();
            let has_answer = !is_new || status::check(&settings);
            println!("{}", Status::read(&settings).line());
            return if has_answer { ExitCode::SUCCESS } else { ExitCode::FAILURE };
        }
        Ok(Command::Version) => {
            println!("{NAME} {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Ok(Command::Help) => {
            println!("{}", help());
            return ExitCode::SUCCESS;
        }
        Err(problem) => {
            eprintln!("{problem}\n\n{}", help());
            return ExitCode::FAILURE;
        }
    }
    let application = gtk::Application::builder()
        .application_id(ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    let app: Rc<RefCell<Option<Rc<App>>>> = Rc::default();
    application.connect_startup(glib::clone!(
        #[strong]
        app,
        move |application| {
            app.replace(Some(App::new(application)));
        }
    ));
    application.connect_activate(glib::clone!(
        #[strong]
        app,
        move |_| {
            if let Some(app) = &*app.borrow() {
                app.open(false, None);
            }
        }
    ));
    application.connect_command_line(move |_, line| {
        let words: Vec<String> =
            line.arguments().iter().skip(1).map(|word| word.to_string_lossy().into_owned()).collect();
        if let (Some(app), Ok(Command::Open { as_panel, page })) = (&*app.borrow(), Command::parse(&words)) {
            app.open(as_panel, page);
        }
        glib::ExitCode::SUCCESS
    });
    application.run().into()
}

/// GTK reserves room for letters as they are without hinting, but draws them hinted, which can make them a pixel
/// taller. That pixel is cut off, or stays behind when the text changes. Without hinting both are the same.
fn whole_letters(settings: &gtk::Settings) {
    settings.set_gtk_xft_antialias(1);
    settings.set_gtk_xft_hinting(0);
    settings.set_gtk_xft_hintstyle(Some("hintnone"));
    settings.set_gtk_hint_font_metrics(false);
    // GTK 4.16 and later ignore the settings above unless told otherwise.
    choose(settings, "gtk-font-rendering", "manual");
}

/// Sets a setting that only newer versions of GTK have. Says whether this one has it.
fn choose(settings: &gtk::Settings, name: &str, choice: &str) -> bool {
    let value = settings
        .find_property(name)
        .and_then(|property| glib::EnumClass::with_type(property.value_type())?.to_value_by_nick(choice));
    if let Some(value) = &value {
        settings.set_property_from_value(name, value);
    }
    value.is_some()
}

impl App {
    fn new(application: &gtk::Application) -> Rc<Self> {
        let (settings, problem) = match Settings::load() {
            Ok(settings) => (settings, None),
            Err(error) => (Settings::default(), Some(format!("{error:#}. Using the defaults for now"))),
        };
        let theme = Theme::load(&settings.ui, desktop_is_light());
        let app = Rc::new(Self {
            gtk: application.clone(),
            provider: gtk::CssProvider::new(),
            settings: RefCell::new(settings),
            theme: RefCell::new(theme),
            data: RefCell::default(),
            slow: RefCell::default(),
            preview: RefCell::default(),
            choices: RefCell::default(),
            busy: Busy::default(),
            differences: RefCell::default(),
            ways: RefCell::default(),
            job: RefCell::default(),
            finished: RefCell::default(),
            unseen: RefCell::default(),
            notice: RefCell::new(problem.map(|text| Notice { text, bad: true })),
            view: RefCell::default(),
            screen: Cell::default(),
            wanted: Cell::new(None),
            activity: RefCell::default(),
            presented: Cell::default(),
            search: OnceCell::new(),
            overview: RefCell::default(),
            page: Cell::new(Page::ALL[0]),
            monitors: RefCell::default(),
            reload_pending: Cell::new(false),
            quitting: Cell::new(false),
            is_shut_down: Cell::new(false),
            waits: Cell::new(false),
        });
        if let Some(settings) = gtk::Settings::default() {
            // A fixed base, so that desktop themes cannot fight with the style sheet.
            settings.set_gtk_theme_name(Some("Default"));
            whole_letters(&settings);
        }
        if let Some(display) = gdk::Display::default() {
            // Above the user's gtk.css, which Noctalia fills with rules for other programs.
            let priority = gtk::STYLE_PROVIDER_PRIORITY_USER + 1;
            gtk::style_context_add_provider_for_display(&display, &app.provider, priority);
        }
        app.apply_style();
        app.watch_theme();
        app.quit_on_signals();
        app.offer_actions();
        app.look_back();
        app.load(true);
        app
    }

    /// What the desktop can ask for through D-Bus.
    fn offer_actions(self: &Rc<Self>) {
        let show = gio::SimpleAction::new("show-job", Some(glib::VariantTy::UINT32));
        let app = Rc::clone(self);
        show.connect_activate(move |_, number| {
            app.show_job(number.and_then(glib::Variant::get).unwrap_or_default());
        });
        self.gtk.add_action(&show);
    }

    fn quit_on_signals(self: &Rc<Self>) {
        let Ok(mut signals) = Signals::new([SIGINT, SIGTERM]) else { return };
        let (sender, receiver) = async_channel::unbounded();
        std::thread::spawn(move || signals.forever().all(|signal| sender.send_blocking(signal).is_ok()));
        let app = Rc::clone(self);
        glib::spawn_future_local(async move {
            while let Ok(signal) = receiver.recv().await {
                app.is_shut_down.set(signal == SIGTERM);
                app.quit();
            }
        });
    }

    /// Ends the program, after the current job has cleaned up behind itself.
    fn quit(&self) {
        self.quitting.set(true);
        self.stop_looking_ahead();
        match &*self.job.borrow() {
            Some(job) => job.cancel.cancel(),
            None => self.gtk.quit(),
        }
    }

    // Look

    fn set_scale(&self, scale: f32) {
        SCALE.set(scale);
        self.apply_style();
    }

    fn apply_style(&self) {
        let theme = self.theme.borrow();
        let look = Look {
            palette: theme.palette.clone(),
            corners: theme.corners,
            animations: theme.animations,
            emblem: self.settings.borrow().ui.logo,
            style: self.settings.borrow().ui.style,
        };
        LOOK.set(Some(Rc::new(look)));
        self.provider.load_from_string(&style::sheet(&theme, scale()));
        if let Some(settings) = gtk::Settings::default() {
            // Dialogs that GTK brings along choose their own colors. New versions have a better name for it.
            let scheme = if theme.palette.is_dark() { "dark" } else { "light" };
            if !choose(&settings, "gtk-interface-color-scheme", scheme) {
                settings.set_gtk_application_prefer_dark_theme(theme.palette.is_dark());
            }
        }
    }

    fn watch_theme(self: &Rc<Self>) {
        let mut monitors = self.monitors.borrow_mut();
        for directory in theme::watched() {
            let file = gio::File::for_path(directory);
            let Ok(monitor) = file.monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
            else {
                continue;
            };
            let app = Rc::clone(self);
            monitor.connect_changed(move |_, _, _, _| {
                // Several files change at once, and each of them more than once.
                if !app.reload_pending.replace(true) {
                    let app = Rc::clone(&app);
                    glib::timeout_add_local_once(Duration::from_millis(150), move || {
                        app.reload_pending.set(false);
                        app.reload_theme();
                    });
                }
            });
            monitors.push(monitor);
        }
    }

    fn reload_theme(self: &Rc<Self>) {
        let theme = Theme::load(&self.settings.borrow().ui, desktop_is_light());
        if *self.theme.borrow() == theme {
            return;
        }
        let resized = self.theme.replace(theme).scale != self.theme.borrow().scale;
        self.apply_style();
        if resized {
            self.rebuild();
        } else {
            // Drawings take their colors when they are drawn.
            self.refresh();
        }
    }

    // Settings

    /// Changes a setting and saves it at once. There is no "Apply" button.
    fn change(self: &Rc<Self>, change: impl FnOnce(&mut Settings)) {
        let before = self.settings.borrow().ui.clone();
        change(&mut self.settings.borrow_mut());
        let result = self.settings.borrow().save();
        if let Err(error) = result {
            self.tell(format!("{error:#}"), true);
        }
        let after = self.settings.borrow().ui.clone();
        if before.window != after.window {
            self.wanted.set(None);
        }
        if before != after {
            self.look_changed(&before, &after);
        }
    }

    fn look_changed(self: &Rc<Self>, before: &Ui, after: &Ui) {
        *self.theme.borrow_mut() = Theme::load(after, desktop_is_light());
        self.apply_style();
        let has_moved = before.side != after.side;
        if before.window != after.window
            || before.scale != after.scale
            || before.size != after.size
            || (has_moved && self.form() == WindowMode::Panel)
        {
            self.rebuild();
        } else if has_moved || before.style != after.style {
            let app = Rc::clone(self);
            // Later, because the button that asked for this is on the page.
            glib::idle_add_local_once(move || app.refresh());
        }
    }

    /// Says something in the line at the bottom. It stays until something new happens or somebody hides it.
    fn tell(self: &Rc<Self>, text: impl Into<String>, bad: bool) {
        self.notice.replace(Some(Notice { text: text.into(), bad }));
        self.update_status();
    }

    /// Takes the last message away.
    fn hush(&self) {
        self.notice.replace(None);
        self.update_status();
    }
}

/// Only GNOME-like desktops have a meaningful light setting. Elsewhere it is just the default.
fn desktop_is_light() -> bool {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
    let known = ["gnome", "unity", "ubuntu", "pantheon", "budgie"].iter().any(|name| desktop.contains(name));
    let schema = "org.gnome.desktop.interface";
    known
        && gio::SettingsSchemaSource::default()
            .and_then(|source| source.lookup(schema, true))
            .is_some_and(|found| found.has_key("color-scheme"))
        && gio::Settings::new(schema).string("color-scheme") != "prefer-dark"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_become_commands() {
        let parse =
            |text: &str| Command::parse(&text.split_whitespace().map(str::to_string).collect::<Vec<_>>());
        let open = |as_panel, page| Ok(Command::Open { as_panel, page });
        assert_eq!(parse(""), open(false, None));
        assert_eq!(parse("Updates"), open(false, Some(Page::Updates)));
        assert_eq!(parse("panel"), open(true, None));
        assert_eq!(parse("panel updates"), open(true, Some(Page::Updates)));
        assert_eq!(parse("status"), Ok(Command::Status { is_new: false }));
        // What the service file in `data/` says.
        assert_eq!(parse("--gapplication-service"), Ok(Command::Service));
        for wrong in ["panel status", "updates storage", "elsewhere", "panel panel"] {
            assert!(parse(wrong).is_err(), "{wrong}");
        }
    }
}
