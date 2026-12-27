//! The interface: one process that keeps working while its window is closed.

mod activity;
mod arrangement;
mod bar;
mod columns;
mod diff;
mod dots;
mod draft;
mod drawings;
#[cfg(debug_assertions)]
mod film;
mod generations;
mod halves;
mod head;
mod jobs;
mod keys;
mod list;
mod logo;
mod messages;
mod mosaic;
mod motion;
mod outlook;
mod overview;
mod page;
mod pane;
mod performance;
#[cfg(debug_assertions)]
mod places;
mod programs;
mod pulse;
mod rail;
mod seek;
mod settings;
mod sheets;
mod sidebar;
mod spot;
mod start;
mod storage;
mod style;
mod system;
mod updates;
mod versions;
mod widgets;
mod window;

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    io::IsTerminal,
    os::unix::process::CommandExt,
    path::Path,
    process::ExitCode,
    rc::Rc,
    time::{Duration, Instant},
};

use gtk::{gdk, gio, glib, prelude::*};
use signal_hook::{
    consts::{SIGINT, SIGTERM},
    iterator::Signals,
};

use crate::{
    ID, NAME, TERMINAL,
    config::{Emblem, Mistakes, Settings, Style, Ui, WindowMode},
    engine::{
        draft::Draft, explain::Problem, links::Removed, preview::Preview, status, status::Status, usage::Part,
    },
    theme::{self, Palette, Theme},
    view::{
        data::{self, Data, Slow},
        words,
    },
};
use messages::Notice;
use outlook::Ahead;
use page::{Page, What};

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

/// What somebody has chosen and not used yet. It stays while the window is closed for a moment.
#[derive(Default)]
struct Choices {
    /// Sources that the next update leaves out.
    left_out: BTreeSet<String>,
    /// Generations to delete.
    marked: BTreeSet<u32>,
    /// The generation whose changes are shown, with these changes once they are known.
    opened: Option<u32>,
    /// Switches and programs that are not in the configuration yet.
    draft: Draft,
    /// What somebody looks at and looks for on the page Programs.
    programs: programs::Choice,
    /// What somebody looks for in the lists of changes, by the title of the list.
    changes: BTreeMap<String, diff::Choice>,
    /// The source whose news are shown.
    source: Option<String>,
    /// What somebody looks for among the packages of the update.
    packages: updates::Choice,
    /// The part of the store whose packages are listed, and those whose versions are shown.
    part: Part,
    unfolded: BTreeSet<String>,
    /// Builds that somebody has let go. They can be taken back until the next clean up.
    let_go: Vec<Removed>,
    /// What is typed into the settings and not saved yet, by the name of the setting.
    typed: BTreeMap<&'static str, String>,
    /// What somebody looks at on the page about performance.
    performance: performance::Choice,
    dots: dots::Choice,
    /// The tab that was seen last on a page without room for everything at once.
    tabs: BTreeMap<Page, char>,
}

/// Work that goes on by itself and shows in one place only.
#[derive(Default)]
struct Busy {
    checking: Cell<bool>,
    weighing: Cell<bool>,
    /// Whether the store has changed while somebody was looking into it.
    is_outdated: Cell<bool>,
    /// Why nobody could look into the store the last time.
    unreadable: RefCell<Option<Problem>>,
    loading: Cell<bool>,
    /// Something has changed since the reading began.
    load_again: Cell<bool>,
    comparing: Cell<bool>,
    /// The question to Nix what an update would bring.
    ahead: RefCell<Ahead>,
}

pub struct App {
    gtk: gtk::Application,
    provider: gtk::CssProvider,
    settings: RefCell<Settings>,
    /// What is in their file and does nothing.
    mistakes: RefCell<Mistakes>,
    theme: RefCell<Theme>,
    data: RefCell<Data>,
    slow: RefCell<Slow>,
    preview: RefCell<Option<Preview>>,
    choices: RefCell<Choices>,
    busy: Busy,
    differences: RefCell<BTreeMap<u32, generations::Difference>>,
    dots: RefCell<dots::Known>,
    /// What happened in the sources that somebody looked at, by name and newest revision.
    ways: RefCell<BTreeMap<(String, String), updates::Way>>,
    job: RefCell<Option<jobs::Job>>,
    /// The last job that did not work, until somebody closes it.
    finished: RefCell<Option<jobs::Finished>>,
    landing: RefCell<Option<activity::landing::Landing>>,
    /// The word for the job that has just worked, and since when that is so.
    done: Cell<Option<(&'static str, Instant)>>,
    unseen: RefCell<Option<jobs::Unseen>>,
    /// What was said and is not gone yet.
    notices: RefCell<Vec<Rc<Notice>>>,
    view: RefCell<Option<window::View>>,
    /// The size of the monitor that the window was on last.
    screen: Cell<Option<(i32, i32)>>,
    /// The form that somebody asked for when starting the program. It wins over the settings until the window closes.
    wanted: Cell<Option<WindowMode>>,
    /// What the computer does, for as long as somebody looks.
    performance: Rc<performance::Feed>,
    overview: overview::Known,
    page: Cell<Page>,
    monitors: RefCell<Vec<gio::FileMonitor>>,
    reload_pending: Cell<bool>,
    quitting: Cell<bool>,
    /// The session ends, and nobody decided that a job has to stop.
    is_shut_down: Cell<bool>,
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
         {NAME} check         Look for updates, then print the same\n\
         {TERMINAL}           The same as the window, in a terminal\n\n\
         Pages: {pages}"
    )
}

pub fn run() -> ExitCode {
    // Here and not in the program that already runs, so that the answer reaches the right terminal.
    let words: Vec<String> = std::env::args().skip(1).collect();
    match Command::parse(&words) {
        Ok(Command::Open { .. } | Command::Service) => {}
        Ok(Command::Status { is_new }) => {
            let (settings, _) = Settings::load();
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
    if !has_display() {
        return open_in_terminal();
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

/// Whether there is a desktop that can show a window.
fn has_display() -> bool {
    let is_set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    // Without a name, a program for Wayland looks for this one.
    let usual = std::env::var_os("XDG_RUNTIME_DIR").map(|folder| Path::new(&folder).join("wayland-0"));
    ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"].into_iter().any(is_set)
        || usual.is_some_and(|socket| socket.exists())
}

/// Without a desktop, the other program shows the same.
fn open_in_terminal() -> ExitCode {
    let is_terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let program = std::env::current_exe().ok().map(|path| path.with_file_name(TERMINAL));
    if let Some(program) = program.filter(|path| is_terminal && path.exists()) {
        // Only comes back if that did not work.
        let error = std::process::Command::new(program).exec();
        eprintln!("{TERMINAL} does not start: {error}");
    } else {
        eprintln!("There is no desktop to show a window. {TERMINAL} does the same in a terminal.");
    }
    ExitCode::FAILURE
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
        let (settings, mistakes) = Settings::load();
        let problem = settings::warning(&mistakes);
        let theme = Theme::load(&settings.ui, desktop_is_light());
        let app = Rc::new(Self {
            gtk: application.clone(),
            provider: gtk::CssProvider::new(),
            settings: RefCell::new(settings),
            mistakes: RefCell::new(mistakes),
            theme: RefCell::new(theme),
            data: RefCell::default(),
            slow: RefCell::default(),
            preview: RefCell::default(),
            choices: RefCell::default(),
            busy: Busy::default(),
            differences: RefCell::default(),
            dots: RefCell::default(),
            ways: RefCell::default(),
            job: RefCell::default(),
            finished: RefCell::default(),
            landing: RefCell::default(),
            done: Cell::default(),
            unseen: RefCell::default(),
            notices: RefCell::new(
                problem.map(|text| Rc::new(Notice { text, bad: true })).into_iter().collect(),
            ),
            view: RefCell::default(),
            screen: Cell::default(),
            wanted: Cell::new(None),
            performance: Rc::default(),
            overview: overview::Known::default(),
            page: Cell::new(Page::ALL[0]),
            monitors: RefCell::default(),
            reload_pending: Cell::new(false),
            quitting: Cell::new(false),
            is_shut_down: Cell::new(false),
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
            self.changed(What::LOOK);
        }
    }

    // Settings

    /// Changes a setting and saves it at once. There is no "Apply" button.
    fn change(self: &Rc<Self>, change: impl FnOnce(&mut Settings)) {
        let before = self.settings.borrow().clone();
        change(&mut self.settings.borrow_mut());
        let after = self.settings.borrow().clone();
        match after.save() {
            // The file is new, and says only what is meant.
            Ok(()) => drop(self.mistakes.take()),
            Err(error) => self.tell(format!("{error:#}"), true),
        }
        if before.ui.window != after.ui.window {
            self.wanted.set(None);
        }
        if before.ui.hidden != after.ui.hidden {
            if let Some(view) = &*self.view.borrow() {
                view.sidebar.choose(self, self.page.get());
            }
        } else if before.ui != after.ui {
            self.look_changed(&before.ui, &after.ui);
        }
        if before.configuration != after.configuration {
            self.preview.replace(None);
            self.load(false);
        }
        if before.programs.source != after.programs.source {
            // Nobody knows yet what there is.
            self.preview.replace(None);
            self.check();
        }
        if before.updates.exact != after.updates.exact {
            if !after.updates.exact {
                self.stop_looking_ahead();
            }
            self.look_ahead();
        }
        self.changed(What::CHOICE);
    }

    fn look_changed(self: &Rc<Self>, before: &Ui, after: &Ui) {
        *self.theme.borrow_mut() = Theme::load(after, desktop_is_light());
        self.apply_style();
        if before.window != after.window
            || before.scale != after.scale
            || before.size != after.size
            || before.style != after.style
            || (before.side != after.side && self.form() == WindowMode::Panel)
        {
            self.rebuild();
        }
    }

    /// Something is different, and it is not worth to say what.
    fn refresh(self: &Rc<Self>) {
        self.changed(What::ALL);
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
    use std::{fs, path::Path};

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

    /// GTK ends the program as soon as somebody opens the second of two widgets with the same name.
    #[test]
    fn every_widget_has_a_name_of_its_own() {
        fn collect(folder: &Path, names: &mut Vec<String>) {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    collect(&path, names);
                } else {
                    let text = fs::read_to_string(&path).unwrap();
                    let lines = text.lines().filter(|line| line.contains("const NAME: &'static str"));
                    names.extend(lines.map(str::to_string));
                }
            }
        }
        let mut names = Vec::new();
        collect(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui"), &mut names);
        names.sort();
        let twice: Vec<_> = names.windows(2).filter(|pair| pair[0] == pair[1]).collect();
        assert!(names.len() > 10 && twice.is_empty(), "{twice:?}");
    }
}
