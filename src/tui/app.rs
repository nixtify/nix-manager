//! Everything that the program knows, and the loop that waits for keys and answers.

use std::{
    io,
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

use anyhow::Result;
use ratatui::{
    DefaultTerminal, Frame,
    crossterm::{
        event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
        execute,
        terminal::{EnterAlternateScreen, enable_raw_mode},
    },
    layout::Rect,
    text::{Line, Span},
};

use super::{
    generations, job,
    look::{self, BAD, CHOSEN, DIM, GOOD, NEWS, STRONG},
    menu::{Answer, Menu},
    programs, system, updates,
};
use crate::{
    config::Settings,
    engine::{
        self,
        draft::{Draft, Wanted},
        explain::{Problem, guarded},
        history::Task,
        prepare, root,
        store::Packages,
        turn::Turn,
        without::Detour,
    },
    paths,
    view::{
        data::Data,
        jobs::{self, Job},
        system::says,
        words,
    },
};

/// How often something that moves is drawn, and how long the program waits if nothing does.
const BEAT: Duration = Duration::from_millis(100);
const REST: Duration = Duration::from_millis(1000);
/// How long something is said.
const SAID: Duration = Duration::from_secs(8);

type Message = Box<dyn FnOnce(&mut App) + Send>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Programs,
    System,
    Updates,
    Generations,
    /// Only there while there is something to say about a job or a new system.
    Job,
}

impl Page {
    const ALL: [Self; 5] = [Self::Programs, Self::System, Self::Updates, Self::Generations, Self::Job];

    fn name(self) -> &'static str {
        match self {
            Self::Programs => "Programs",
            Self::System => "System",
            Self::Updates => "Updates",
            Self::Generations => "Generations",
            Self::Job => "Job",
        }
    }
}

/// Something that is said in passing.
struct Said {
    text: String,
    is_bad: bool,
    since: Instant,
}

pub struct App {
    pub data: Data,
    pub settings: Settings,
    pub draft: Draft,
    pub installed: Option<Arc<Packages>>,
    pub page: Page,
    pub menu: Option<Menu>,
    pub programs: programs::State,
    pub system: system::State,
    pub updates: updates::State,
    pub generations: generations::State,
    pub job: job::State,
    /// Whether there is only room for a list or its details.
    is_narrow: bool,
    /// Which of both it is then.
    pub shows_details: bool,
    /// Counts the pictures, for what turns while something goes on.
    pub beat: usize,
    /// A job that needs the terminal for the password first.
    asks: Option<Job>,
    said: Option<Said>,
    sender: Sender<Message>,
    /// How many answers are on their way.
    pending: usize,
    is_loading: bool,
    is_over: bool,
}

/// Shows everything until somebody leaves. `place` is a folder, perhaps with the name of a computer behind a `#`.
pub fn run(place: Option<String>) -> Result<()> {
    let (mut settings, mistakes) = Settings::load();
    if let Some(place) = place {
        let (folder, host) = place.split_once('#').unwrap_or((&place, ""));
        let folder = paths::expand(folder);
        settings.configuration.folder = std::path::absolute(&folder).unwrap_or(folder).display().to_string();
        if !host.is_empty() {
            settings.configuration.host = host.into();
        }
    }
    root::ask_here();
    let (sender, receiver) = mpsc::channel();
    let mut app = App::new(settings, sender);
    if !mistakes.is_empty() {
        app.tell("Some settings mean nothing. The window shows which, on the page Settings", true);
    }
    app.load(true);
    let mut terminal = ratatui::try_init()?;
    let result = app.go(&mut terminal, &receiver);
    ratatui::restore();
    result
}

impl App {
    fn new(settings: Settings, sender: Sender<Message>) -> Self {
        Self {
            settings,
            sender,
            data: Data::default(),
            draft: Draft::default(),
            installed: None,
            page: Page::default(),
            menu: None,
            programs: programs::State::default(),
            system: system::State::default(),
            updates: updates::State::default(),
            generations: generations::State::default(),
            job: job::State::default(),
            is_narrow: false,
            shows_details: false,
            beat: 0,
            asks: None,
            said: None,
            pending: 0,
            is_loading: false,
            is_over: false,
        }
    }

    fn go(&mut self, terminal: &mut DefaultTerminal, receiver: &Receiver<Message>) -> Result<()> {
        let mut is_new = true;
        while !self.is_over {
            if let Some(job) = self.asks.take() {
                self.ask(terminal, receiver, job)?;
                is_new = true;
            }
            let moves = self.job.is_running() || self.pending > 0 || self.programs.is_waiting();
            if is_new || moves {
                self.beat += 1;
                terminal.draw(|frame| self.draw(frame))?;
            }
            is_new = false;
            if event::poll(if moves { BEAT } else { REST })? {
                match event::read()? {
                    Event::Key(key) if key.kind != KeyEventKind::Release => self.key(key),
                    _ => {}
                }
                is_new = true;
            }
            while let Ok(message) = receiver.try_recv() {
                message(self);
                is_new = true;
            }
            if self.said.as_ref().is_some_and(|said| said.since.elapsed() > SAID) {
                (self.said, is_new) = (None, true);
            }
            programs::wait(self);
        }
        Ok(())
    }

    /// Lets the system ask for the password. It does that in the terminal, unless a desktop has a window for it.
    fn ask(&mut self, terminal: &mut DefaultTerminal, receiver: &Receiver<Message>, job: Job) -> Result<()> {
        ratatui::restore();
        println!("{}. The system asks for the password.\n", job.subject.title);
        self.launch(job);
        while self.job.is_asking() {
            receiver.recv()?(self);
        }
        root::come_back();
        enable_raw_mode()?;
        execute!(io::stdout(), EnterAlternateScreen)?;
        terminal.clear()?;
        Ok(())
    }

    /// Does something slow on a thread of its own. `then` gets what came out of it.
    pub fn background<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> Result<T> + Send + 'static,
        then: impl FnOnce(&mut Self, Result<T>) + Send + 'static,
    ) {
        self.pending += 1;
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let result = guarded(work);
            let _ = sender.send(Box::new(move |app: &mut Self| {
                app.pending -= 1;
                then(app, result);
            }));
        });
    }

    /// For a thread that has more to say than one answer.
    pub fn line(&self) -> impl Fn(Message) + Send + use<> {
        let sender = self.sender.clone();
        move |message| _ = sender.send(message)
    }

    pub fn tell(&mut self, text: impl Into<String>, is_bad: bool) {
        self.said = Some(Said { text: text.into(), is_bad, since: Instant::now() });
    }

    /// Reads everything again that can have changed.
    pub fn load(&mut self, may_check: bool) {
        if self.is_loading {
            return;
        }
        self.is_loading = true;
        let (settings, is_start) = (self.settings.clone(), !self.data.is_loaded);
        self.background(
            move || {
                let left = engine::pick_up();
                Ok((Data::load(&settings), left.filter(|_| is_start)))
            },
            move |app, result| {
                app.is_loading = false;
                let (data, left) = match result {
                    Ok(found) => found,
                    Err(error) => {
                        return app.tell(format!("The state of the system cannot be read: {error}"), true);
                    }
                };
                app.data = data;
                if let Some(place) = app.data.place.as_ref().filter(|_| is_start) {
                    app.draft = Draft::recall(place);
                }
                app.settle();
                if let Some(left) = left {
                    app.tell(left, true);
                }
                programs::refresh(app);
                let wants_check = app.settings.updates.check && !app.data.check.is_fresh();
                if may_check && wants_check && !app.data.inputs.is_empty() {
                    updates::check(app);
                }
            },
        );
    }

    fn settle(&mut self) {
        self.draft.settle(&self.data.switches, self.data.home.lists());
    }

    /// Takes one more step towards the next build. Nothing is written before that, but whether it can be written is
    /// found out at once.
    pub fn want(&mut self, change: impl FnOnce(&mut Wanted)) {
        self.draft.change(change);
        if let Some(place) = &self.data.place {
            let wanted = self.draft.now();
            let programs = self.data.home.lists().map(|lists| wanted.changes(lists)).unwrap_or_default();
            if let Err(error) = prepare::plan(place, &programs, &wanted.switches) {
                self.draft.undo();
                let problem = Problem::of(&error);
                return self.tell(format!("{problem}. {}", problem.text()), true);
            }
        }
        self.keep_draft();
    }

    fn keep_draft(&mut self) {
        self.settle();
        if let Err(error) = self.draft.remember() {
            self.tell(format!("This is lost when you leave: {error}"), true);
        }
    }

    fn undo(&mut self) {
        if self.draft.now().count() == 0 {
            return self.tell("There is nothing to take back", false);
        }
        self.draft.undo();
        self.keep_draft();
    }

    /// Builds the system with everything that is changed.
    fn build(&mut self) {
        let task = jobs::preparing(Default::default(), &self.data, self.draft.now());
        self.order(task);
    }

    /// Asks, then writes the changes without building anything, such as for a system that is about to be installed.
    fn write(&mut self) {
        let count = self.draft.now().count();
        if count == 0 {
            return self.tell("There is nothing to write", false);
        }
        let write = |app: &mut Self| {
            let Some(place) = app.data.place.clone() else { return };
            let Some(_turn) = Turn::take().filter(|_| !app.job.is_running()) else {
                return app.tell("Wait until the other job is done", true);
            };
            let wanted = app.draft.now();
            let programs = app.data.home.lists().map(|lists| wanted.changes(lists)).unwrap_or_default();
            match prepare::write(&place, &programs, &wanted.switches) {
                Ok(()) => app.tell("Written. The next build brings it", false),
                Err(error) => {
                    let problem = Problem::of(&error);
                    app.tell(format!("{problem}. {}", problem.text()), true);
                }
            }
            app.load(false);
        };
        let title = format!("Write {} without a build?", words::count(count, "change"));
        let text = "They stand in your configuration then, and come with whatever builds it next.";
        self.menu = Some(Menu::confirm(title, text, "Write", write));
    }

    /// Does the same job without the programs that it stopped at, and keeps in mind that nobody wants them right now.
    pub fn go_around(&mut self, detour: Detour) {
        if let Some(lists) = self.data.home.lists() {
            self.draft.change(|wanted| detour.choose(wanted, lists));
        }
        self.keep_draft();
        self.order(detour.task);
    }

    /// Starts what somebody asked for.
    pub fn order(&mut self, task: Task) {
        if self.job.is_running() {
            return self.tell("One thing at a time. Wait until this is done", true);
        }
        let job = match Job::of(task, &self.data, &self.settings) {
            Ok(job) => job,
            Err(why) => return self.tell(why, true),
        };
        if job.needs_password && !root::is_root() {
            self.asks = Some(job);
        } else {
            self.launch(job);
        }
    }

    pub fn go_to(&mut self, page: Page) {
        (self.page, self.shows_details) = (page, false);
        match page {
            // Somebody may have changed a file in the meantime.
            Page::Programs | Page::System => self.load(false),
            Page::Generations => generations::open(self),
            Page::Updates | Page::Job => {}
        }
    }

    /// The pages that there are right now.
    fn pages(&self) -> impl DoubleEndedIterator<Item = Page> + use<> {
        let has_job = self.has_job();
        Page::ALL.into_iter().filter(move |page| *page != Page::Job || has_job)
    }

    fn turn_page(&mut self, is_back: bool) {
        let at = self.pages().position(|page| page == self.page).unwrap_or(0);
        let count = self.pages().count();
        let next = if is_back { at + count - 1 } else { at + 1 } % count;
        if let Some(page) = self.pages().nth(next) {
            self.go_to(page);
        }
    }

    fn key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return self.leave();
        }
        if let Some(menu) = self.menu.take() {
            // The answer can open another menu.
            if let Some(menu) = menu.key(self, key) {
                self.menu = Some(menu);
            }
            return;
        }
        if self.is_narrow && !self.programs.is_typing() && self.turn_side(key.code) {
            return;
        }
        let is_taken = match self.page {
            Page::Programs => programs::key(self, key),
            Page::System => system::key(self, key),
            Page::Updates => updates::key(self, key),
            Page::Generations => generations::key(self, key),
            Page::Job => job::key(self, key),
        };
        if is_taken || key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
            return;
        }
        match key.code {
            KeyCode::Tab => self.turn_page(false),
            KeyCode::BackTab => self.turn_page(true),
            KeyCode::Char(digit @ '1'..='5') => {
                let page = Page::ALL[digit as usize - '1' as usize];
                if self.pages().any(|other| other == page) {
                    self.go_to(page);
                }
            }
            KeyCode::Char('q') => self.leave(),
            KeyCode::Char('u') => self.undo(),
            KeyCode::Char('b') => self.build(),
            KeyCode::Char('w') => self.write(),
            KeyCode::Char('?') => self.help(),
            _ => {}
        }
    }

    /// Goes from a list to its details and back, where there is no room for both.
    fn turn_side(&mut self, key: KeyCode) -> bool {
        self.shows_details = match key {
            KeyCode::Char('i') => !self.shows_details,
            KeyCode::Right if !self.shows_details => true,
            KeyCode::Left | KeyCode::Esc if self.shows_details => false,
            _ => return false,
        };
        true
    }

    fn leave(&mut self) {
        if !self.job.is_running() {
            self.is_over = true;
        } else if self.job.is_critical() {
            self.tell("The system is changing right now. That is over in a moment", true);
        } else {
            let text = "It stops, and your system stays as it is.";
            self.menu =
                Some(Menu::confirm("Leave in the middle of this?", text, "Stop it and leave", |app| {
                    app.job.stop();
                    app.is_over = true;
                }));
        }
    }

    fn help(&mut self) {
        let keys = [
            ("1 to 5, Tab", "go to a page"),
            ("↑ ↓, j k, PgUp PgDn", "choose something"),
            ("Enter", "everything that can be done with it"),
            ("Space", "switch it on or off, or mark it"),
            ("/", "search on the page Programs"),
            ("i", "details, where there is no room for both"),
            ("J K", "scroll in the details"),
            ("b", "build the system with all changes"),
            ("w", "only write the changes, and build nothing"),
            ("u", "take the last change back"),
            ("q, Ctrl+C", "leave. Changes that are not built are kept"),
        ];
        let answers =
            keys.iter().map(|(key, text)| Answer::new(*key, look::fit(key, 21) + text, "")).collect();
        self.menu = Some(Menu::choose("Keys", answers, |_, _| {}));
    }

    fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        if area.width < 40 || area.height < 10 {
            frame.render_widget("This needs a little more room", area);
            return;
        }
        let row = |y| Rect { y, height: 1, ..area };
        if self.page == Page::Job && !self.has_job() {
            self.page = Page::Programs;
        }
        self.draw_head(frame, row(area.y));
        let inside = Rect { y: area.y + 1, height: area.height - 3, ..area };
        let narrow = match self.page {
            Page::Programs => programs::NARROW,
            Page::System => system::NARROW,
            Page::Updates => updates::NARROW,
            Page::Generations => generations::NARROW,
            Page::Job => 0,
        };
        self.is_narrow = area.width < narrow;
        match self.page {
            Page::Programs => programs::draw(self, frame, inside),
            Page::System => system::draw(self, frame, inside),
            Page::Updates => updates::draw(self, frame, inside),
            Page::Generations => generations::draw(self, frame, inside),
            Page::Job => job::draw(self, frame, inside),
        }
        self.draw_state(frame, row(area.bottom() - 2));
        match &self.menu {
            Some(menu) => draw_hints(frame, row(area.bottom() - 1), menu.hints()),
            None => draw_hints(frame, row(area.bottom() - 1), &self.hints()),
        }
        if let Some(mut menu) = self.menu.take() {
            menu.draw(frame, inside);
            self.menu = Some(menu);
        }
        look::simplify(frame.buffer_mut());
    }

    fn draw_head(&self, frame: &mut Frame, area: Rect) {
        let mut spans = vec![Span::raw(" ")];
        let is_narrow = area.width < 84;
        for (at, page) in self.pages().enumerate() {
            let is_here = page == self.page;
            let number = if page == Page::Job { Page::ALL.len() } else { at + 1 };
            let style = if is_here { CHOSEN } else { look::NORMAL };
            spans.push(Span::styled(format!(" {number} {} ", page.name()), style));
            let news = self.data.news().len();
            if page == Page::Updates && news > 0 {
                spans.push(Span::styled(format!("{news} "), NEWS));
            }
            if page == Page::Job && self.job.is_running() {
                spans.push(Span::styled(format!("{} ", look::turning(self.beat)), GOOD));
            }
        }
        frame.render_widget(Line::from(spans), area);
        if let Some(place) = self.data.place.as_ref().filter(|_| !is_narrow) {
            let folder = paths::display(&PathBuf::from(&place.folder));
            let name = Line::from(vec![
                Span::styled(format!("{folder} "), DIM),
                Span::styled(format!("{} ", place.host), STRONG),
            ]);
            frame.render_widget(name.right_aligned(), area);
        }
    }

    /// What is changed and not built, or what is said in passing.
    fn draw_state(&self, frame: &mut Frame, area: Rect) {
        let width = usize::from(area.width).saturating_sub(2);
        let line = if let Some(said) = &self.said {
            let style = if said.is_bad { BAD } else { GOOD };
            Line::styled(format!(" {}", look::cut(&said.text, width)), style)
        } else if self.job.is_running() && self.page == Page::Job {
            // It is about to be built.
            Line::default()
        } else if let count @ 1.. = self.draft.now().count() {
            let text = format!("{}, not built. ", words::count(count, "change"));
            let changes = self.says().join(", ");
            let changes = look::cut(&changes, width.saturating_sub(look::wide(&text)));
            Line::from(vec![Span::styled(format!(" {text}"), NEWS), Span::styled(changes, DIM)])
        } else if !self.data.is_loaded {
            Line::styled(" Reading your system", DIM)
        } else if self.data.place.is_none() {
            let text = " No configuration was found. Start this with its folder: nix-manager-tui FOLDER#NAME";
            Line::styled(look::cut(text, width), BAD)
        } else if self.data.needs_restart {
            Line::styled(" A restart brings the last part of your system", NEWS)
        } else {
            Line::default()
        };
        frame.render_widget(line, area);
    }

    /// Every change in a few words.
    fn says(&self) -> Vec<String> {
        let wanted = self.draft.now();
        let switches = says(&wanted.switches).into_iter();
        let programs = wanted.programs.iter().map(|(name, wish)| {
            let what = match &wish.line {
                None => "removed",
                Some(line) if !line.is_on => "off",
                Some(_) => "in",
            };
            format!("{name} {what}")
        });
        switches.chain(programs).collect()
    }

    fn hints(&self) -> Vec<(&'static str, String)> {
        let mut hints = match self.page {
            Page::Programs => programs::hints(self),
            Page::System => system::hints(self),
            Page::Updates => updates::hints(self),
            Page::Generations => generations::hints(self),
            Page::Job => return job::hints(self),
        };
        if !self.programs.is_typing() {
            if self.draft.now().count() > 0 {
                hints.splice(0..0, [("b", "build"), ("w", "write"), ("u", "undo")]);
            }
            if self.is_narrow {
                hints.insert(0, ("i", if self.shows_details { "the list" } else { "details" }));
            }
            hints.extend([("?", "keys"), ("q", "leave")]);
        }
        hints.into_iter().map(|(key, text)| (key, text.into())).collect()
    }
}

fn draw_hints<T: AsRef<str>>(frame: &mut Frame, area: Rect, hints: &[(&str, T)]) {
    let wide = |(key, text): &(&str, T)| look::wide(key) + look::wide(text.as_ref()) + 4;
    // Where the others are found is said in any case.
    let is_last = |hint: &&(&str, T)| hint.0 == "?";
    let mut left = usize::from(area.width).saturating_sub(hints.iter().find(is_last).map_or(0, wide));
    let mut spans = Vec::new();
    for hint @ (key, text) in hints {
        if !is_last(&hint) {
            let Some(rest) = left.checked_sub(wide(hint)) else {
                left = 0;
                continue;
            };
            left = rest;
        }
        spans.extend([
            Span::styled(format!(" {key} "), STRONG),
            Span::styled(format!("{}  ", text.as_ref()), DIM),
        ]);
    }
    frame.render_widget(Line::from(spans), area);
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::engine::{
        draft::Wish,
        lists::{Form, Line as Place},
    };

    /// What stands on the screen, one line below the other.
    fn picture(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let cells = terminal.backend().buffer().content().chunks(width.into());
        cells.map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>() + "\n").collect()
    }

    fn app() -> App {
        let mut app = App::new(Settings::default(), mpsc::channel().0);
        app.data.is_loaded = true;
        app
    }

    #[test]
    fn every_page_fits_every_terminal() {
        let mut app = app();
        for (width, height) in [(1, 1), (40, 10), (60, 11), (80, 24), (300, 90)] {
            for page in Page::ALL {
                app.page = page;
                for side in [false, true] {
                    app.shows_details = side;
                    let text = picture(&mut app, width, height);
                    assert_eq!(text.contains("1 Programs"), width >= 40, "{width}\n{text}");
                    app.help();
                    picture(&mut app, width, height);
                    app.menu = None;
                }
            }
        }
    }

    #[test]
    fn a_change_is_named_until_it_is_built() {
        let mut app = app();
        let line = Place {
            list: "programs.nix".into(),
            category: "Games".into(),
            is_on: false,
            form: Form::default(),
        };
        app.draft.change(|wanted| wanted.wish("lutris", Wish { line: Some(line), allow: None }));
        let text = picture(&mut app, 80, 24);
        assert!(text.contains("1 change, not built. lutris off"), "{text}");
        assert!(text.contains(" b build   w write   u undo "), "{text}");
        app.draft.undo();
        assert!(!picture(&mut app, 80, 24).contains("not built"));
    }

    #[test]
    fn keys_reach_what_is_in_front() {
        let mut app = app();
        let press = |app: &mut App, key| app.key(KeyEvent::from(key));
        press(&mut app, KeyCode::Char('?'));
        assert!(picture(&mut app, 80, 24).contains("take the last change back"));
        press(&mut app, KeyCode::Char('3'));
        assert!(app.page == Page::Programs);
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('3'));
        assert!(app.page == Page::Updates);
        press(&mut app, KeyCode::BackTab);
        assert!(app.page == Page::System);
        // While somebody types, a letter is a letter. Nobody asks for the list of packages here.
        app.programs.is_fetching = true;
        press(&mut app, KeyCode::Char('1'));
        press(&mut app, KeyCode::Char('/'));
        press(&mut app, KeyCode::Char('q'));
        assert!(!app.is_over);
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('q'));
        assert!(app.is_over);
    }
}
