//! What the computer does right now, and which programs make it do that. Everything is at one glance, and a click on a
//! pane shows more of it.

mod blocks;
mod columns;
mod cores;
mod device;
mod ending;
mod feed;
mod graphics;
mod memory;
mod order;
mod picture;
mod plans;
mod processes;
mod processor;
mod program;
mod record;
mod traffic;
mod words;

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use gtk::{gdk, glib, prelude::*};

use super::{
    App,
    arrangement::Arrangement,
    bar::{Action, Bar},
    head::Head,
    page::{Living, Page, What},
    words::{count, moment},
};
use crate::engine::{check::now, performance::Moment};
use device::Device;
use ending::{Endings, Stage, obstacle};
pub use feed::Feed;
use graphics::{Card, Video};
use memory::Memory;
use order::{Ranking, Sort, Wish, brightest, is_old, leader};
use processes::{Act, Processes, turns};
use processor::Processor;
use program::{Program, Subject};
use record::{Record, key, process_key};
use traffic::Traffic;

/// What somebody has chosen here. It stays while the window is closed.
#[derive(Clone, Default)]
pub struct Choice {
    /// The pane that is large.
    large: Option<char>,
    /// The program or the process that is chosen, by its key.
    chosen: Option<String>,
    wish: Wish,
    /// Since when the numbers stand still.
    held: i64,
}

pub struct Performance {
    app: Rc<App>,
    me: Weak<Self>,
    head: Head,
    panes: Arrangement,
    processor: Processor,
    card: Card,
    video: Video,
    memory: Memory,
    disks: Traffic,
    network: Traffic,
    processes: Processes,
    program: Program,
    ranking: RefCell<Ranking>,
    /// What the page is about as long as nobody has chosen anything: a program, and a device.
    main: RefCell<Option<String>>,
    bright: Cell<Option<char>>,
}

impl Performance {
    pub fn new(app: &Rc<App>) -> Rc<Self> {
        let page = Rc::new_cyclic(|me: &Weak<Self>| {
            let turn = |letter: char| {
                let me = me.clone();
                move || {
                    if let Some(page) = me.upgrade() {
                        page.grow(letter);
                    }
                }
            };
            let acting = me.clone();
            let act = move |act: Act| {
                if let Some(page) = acting.upgrade() {
                    page.act(act);
                }
            };
            Self {
                app: Rc::clone(app),
                me: me.clone(),
                head: Head::new(),
                panes: Arrangement::new(app, Page::Performance, plans::plans(None, true)),
                processor: Processor::new(turn(plans::PROCESSOR)),
                card: Card::new(turn(plans::GRAPHICS)),
                video: Video::new(turn(plans::VIDEO)),
                memory: Memory::new(turn(plans::MEMORY)),
                disks: Traffic::disks(turn(plans::DISKS)),
                network: Traffic::network(turn(plans::NETWORK)),
                processes: Processes::new(act),
                program: Program::new(),
                ranking: RefCell::default(),
                main: RefCell::default(),
                bright: Cell::default(),
            }
        });
        page.build();
        page
    }

    fn build(&self) {
        self.panes.set_head(&self.head.widget);
        for (letter, device) in self.devices() {
            self.panes.put(letter, "", &device.pane);
        }
        self.panes.put(plans::PROCESSES, "Processes", &self.processes.pane);
        self.panes.put(plans::PROGRAM, "Program", &self.program.pane);
        let keys = gtk::EventControllerKey::new();
        let me = self.me.clone();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let is_plain =
                !modifiers.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK);
            match me.upgrade().filter(|_| is_plain) {
                Some(page) if page.press(key) => glib::Propagation::Stop,
                _ => glib::Propagation::Proceed,
            }
        });
        self.panes.widget().add_controller(keys);
        let me = self.me.clone();
        self.processes.when_changed(move || {
            if let Some(page) = me.upgrade() {
                page.show_list();
            }
        });
    }

    fn devices(&self) -> [(char, &Device); 6] {
        [
            (plans::PROCESSOR, &*self.processor.device),
            (plans::GRAPHICS, &*self.card.device),
            (plans::VIDEO, &*self.video.device),
            (plans::MEMORY, &*self.memory.device),
            (plans::DISKS, &*self.disks.device),
            (plans::NETWORK, &*self.network.device),
        ]
    }

    fn feed(&self) -> &Rc<Feed> {
        &self.app.performance
    }

    fn endings(&self) -> &Rc<Endings> {
        &self.app.performance.endings
    }

    fn choice(&self) -> Choice {
        self.app.choices.borrow().performance.clone()
    }

    /// Changes what is chosen, and shows that.
    fn choose(&self, change: impl FnOnce(&mut Choice)) {
        change(&mut self.app.choices.borrow_mut().performance);
        self.app.changed_on(&[Page::Performance], What::CHOICE);
    }

    /// Makes a pane large, or small again if it is.
    fn grow(&self, letter: char) {
        self.choose(|choice| {
            choice.large = Some(letter).filter(|_| choice.large != Some(letter));
            // The list shows who is behind what somebody looks at.
            choice.wish.sort = match choice.large {
                Some(plans::GRAPHICS) => Sort::Graphics,
                Some(plans::VIDEO) => Sort::Video,
                Some(plans::MEMORY) => Sort::Memory,
                Some(plans::DISKS) => Sort::Disk,
                Some(plans::PROCESSOR) | None => Sort::Processor,
                _ => choice.wish.sort,
            };
        });
    }

    fn act(&self, act: Act) {
        match act {
            Act::Choose(None) => {
                // A row can be missing because of what somebody types. The program is still there.
                let is_there = self.with_subject(&self.choice(), |_| ()).is_some();
                if !is_there {
                    self.choose(|choice| choice.chosen = None);
                }
            }
            Act::Choose(chosen) => {
                self.endings().keep();
                self.choose(|choice| choice.chosen = chosen);
            }
            Act::Turn(key) => self.choose(|choice| {
                if !choice.wish.open.remove(&key) {
                    choice.wish.open.insert(key);
                }
            }),
            Act::Sort(sort) => {
                self.choose(|choice| choice.wish.sort = sort);
                self.processes.start();
            }
            Act::Seek(sought) => {
                if self.choice().wish.sought != sought {
                    self.choose(|choice| choice.wish.sought = sought);
                    self.processes.start();
                }
            }
            Act::Grow => self.grow(plans::PROCESSES),
        }
    }

    /// The keys of the page, while nothing on it wants letters for itself.
    fn press(&self, key: gdk::Key) -> bool {
        let choice = self.choice();
        if let Some(is_open) = turns(key).filter(|_| self.processes.has_keyboard()) {
            let Some(key) = choice.chosen else { return false };
            if choice.wish.open.contains(&key) != is_open {
                self.act(Act::Turn(key));
            }
            return true;
        }
        let number = key.to_unicode().and_then(|key| key.to_digit(10)).map(|number| number as usize);
        match key {
            gdk::Key::t | gdk::Key::Delete => self.ask_to_end(),
            gdk::Key::k => self.endings().force(),
            _ => {
                let Some(letter) = number.and_then(|number| plans::LARGE.get(number.checked_sub(1)?)) else {
                    return false;
                };
                self.grow(*letter);
            }
        }
        true
    }

    fn ask_to_end(&self) {
        let choice = self.choice();
        let asked = self.with_subject(&choice, |subject| {
            let key = choice.chosen.clone().unwrap_or_default();
            obstacle(&subject).is_none().then(|| {
                let record = self.feed().record.borrow();
                if let Some(moment) = &record.moment {
                    self.endings().ask(moment, key, subject);
                }
            })
        });
        if asked.flatten().is_some()
            && let Some(view) = &*self.app.view.borrow()
        {
            view.dock.take_keyboard();
        }
    }

    /// Does something with the program that is chosen, if it still runs.
    fn with_subject<T>(&self, choice: &Choice, act: impl FnOnce(Subject) -> T) -> Option<T> {
        let record = self.feed().record.borrow();
        find(record.moment.as_ref()?, choice.chosen.as_deref()?).map(act)
    }

    // What the page shows

    /// The large pane and everything that belongs to that.
    fn arrange(&self, choice: &Choice, has_graphics: bool) {
        for (letter, device) in self.devices() {
            let is_there = has_graphics || !matches!(letter, plans::GRAPHICS | plans::VIDEO);
            device.pane.set_visible(is_there);
            let is_large = choice.large == Some(letter);
            if letter == plans::PROCESSOR {
                self.processor.set_large(is_large);
            } else {
                device.set_large(is_large);
            }
        }
        self.processes.set_large(choice.large == Some(plans::PROCESSES));
        let large =
            choice.large.filter(|large| has_graphics || !matches!(*large, plans::GRAPHICS | plans::VIDEO));
        self.panes.rearrange(plans::plans(large, has_graphics));
    }

    /// Shows the last look at the computer.
    fn show(&self) {
        let (choice, record) = (self.choice(), self.feed().record.borrow());
        let has_graphics = record.moment.as_ref().is_none_or(|moment| !moment.about.cards.is_empty());
        self.arrange(&choice, has_graphics);
        self.head.show("Performance", &record.moment.as_ref().map(computer).unwrap_or_default());
        let main = leader(&record, self.main.borrow().as_deref());
        self.main.replace(main.clone());
        let Some(moment) = &record.moment else {
            self.show_rows(&choice, &record);
            return;
        };
        let bright = choice.large.or_else(|| brightest(&busy(moment), self.bright.get()));
        self.bright.set(bright);
        let is_bright = |letter: char| bright == Some(letter);

        let chosen = choice.chosen.as_deref().and_then(|key| find(moment, key));
        let is_chosen = chosen.is_some();
        let subject = chosen.or_else(|| find(moment, &main?));
        let own = |bytes: Option<u64>| subject.map(|subject| subject.name().to_string()).zip(bytes);
        self.processor.show(&record, is_bright(plans::PROCESSOR));
        self.card.show(&record, is_bright(plans::GRAPHICS));
        let video = own(subject.and_then(|subject| subject.usage().video_memory));
        self.video.show(&record, video, is_chosen, is_bright(plans::VIDEO));
        let memory = own(subject.map(|subject| subject.usage().memory));
        self.memory.show(&record, memory, is_chosen, is_bright(plans::MEMORY));
        self.disks.show(&record, is_bright(plans::DISKS));
        self.network.show(&record, is_bright(plans::NETWORK));
        self.program.show(&record, subject, is_chosen);
        self.show_rows(&choice, &record);
    }

    fn show_list(&self) {
        self.show_rows(&self.choice(), &self.feed().record.borrow());
    }

    fn show_rows(&self, choice: &Choice, record: &Record) {
        let wish = &choice.wish;
        let moment = record.moment.as_ref();
        let lines = moment.map_or_else(Vec::new, |moment| self.ranking.borrow().lines(moment, wish));
        let main = choice.chosen.clone().or_else(|| self.main.borrow().clone());
        let closing = self.endings().closing();
        let has_graphics = moment.is_some_and(|moment| !moment.about.cards.is_empty());
        let frame = (wish.sort, wish.sought.as_str());
        self.processes.frame(frame, has_graphics, main.as_deref(), closing.as_deref());
        let all = moment.map_or(0, |moment| moment.groups.len());
        self.processes.show(lines, all, &nothing(wish, moment.is_some()));
        self.processes.choose(choice.chosen.as_deref());
    }
}

impl Living for Performance {
    fn widget(&self) -> gtk::Widget {
        self.panes.widget()
    }

    fn update(&self, what: What) {
        if what == What::JOB || what == What::PREVIEW {
            return;
        }
        let sort = self.choice().wish.sort;
        let may_move = !self.processes.has_keyboard();
        self.ranking.borrow_mut().sort(&self.feed().record.borrow(), sort, may_move);
        self.show();
    }

    fn bar(&self) -> Bar {
        let choice = self.choice();
        if let Some(shown) = self.endings().shown() {
            return self.question(shown.title, shown.detail, shown.stage);
        }
        let hold = self.hold();
        if let Some(bar) = self.with_subject(&choice, |subject| self.chosen(&subject)) {
            return bar;
        }
        if self.feed().is_held() {
            let detail = format!("Since {}. Your programs go on.", moment(choice.held));
            return Bar::new("The numbers stand still", detail).action(hold.best());
        }
        let record = self.feed().record.borrow();
        let Some(now) = &record.moment else { return Bar::default() };
        let old: Vec<&str> =
            now.groups.iter().filter(|group| is_old(&group.origin)).map(|group| &*group.name).collect();
        let is_only_old = choice.wish.is_only_old;
        if old.is_empty() && !is_only_old {
            return Bar::new("Every program is current", "All of them run the version that the system has")
                .action(hold);
        }
        let detail = format!("{}. Open them again to get the new one.", old.join(", "));
        let title = match old.len() {
            1 => "1 program runs an old version".into(),
            all => format!("{} run an old version", count(all, "program")),
        };
        let me = self.me.clone();
        let show = Action::new("", if is_only_old { "Show all" } else { "Show" }, move || {
            if let Some(page) = me.upgrade() {
                page.choose(|choice| choice.wish.is_only_old = !is_only_old);
                page.processes.start();
            }
        });
        Bar::new(title, detail).action(hold).action(show)
    }

    fn shown(&self, is_shown: bool) {
        let feed = self.feed();
        if !is_shown {
            self.endings().keep();
            feed.rest();
            return;
        }
        let app = Rc::downgrade(&self.app);
        feed.watch(move || {
            if let Some(app) = app.upgrade() {
                app.changed_on(&[Page::Performance], What::DATA);
            }
        });
        let app = Rc::downgrade(&self.app);
        self.endings().when_changed(move |outcome| {
            let Some(app) = app.upgrade() else { return };
            if let Some((text, is_bad)) = outcome {
                app.tell(text, is_bad);
            }
            app.changed_on(&[Page::Performance], What::CHOICE);
        });
    }

    fn back(&self) -> bool {
        let choice = self.choice();
        if self.endings().keep() {
            self.processes.take_keyboard();
            true
        } else if !choice.wish.sought.is_empty() {
            // The search empties itself.
            false
        } else if choice.chosen.is_some() {
            self.choose(|choice| choice.chosen = None);
            true
        } else if choice.large.is_some() {
            self.choose(|choice| choice.large = None);
            true
        } else {
            false
        }
    }
}

// The bar
impl Performance {
    /// Runs something of this page, if it is still there.
    fn run(&self, act: impl Fn(&Self) + 'static) -> impl Fn() + 'static {
        let me = self.me.clone();
        move || {
            if let Some(page) = me.upgrade() {
                act(&page);
            }
        }
    }

    /// Lets the numbers stand still, or go on.
    fn hold(&self) -> Action {
        let is_held = self.feed().is_held();
        let turn = self.run(move |page| {
            page.feed().hold(!is_held);
            page.choose(|choice| choice.held = now());
        });
        if is_held {
            Action::new("play", "Go on", turn).hint("Show what happens right now")
        } else {
            let hint = "The numbers on this page stand still. Your programs go on";
            Action::new("pause", "Pause view", turn).hint(hint).quiet()
        }
    }

    fn chosen(&self, subject: &Subject) -> Bar {
        let end = Action::new("stop", "End", self.run(Self::ask_to_end)).hint("Ask it to close (T)");
        let obstacle = obstacle(subject);
        let end = end.ready(obstacle.is_none());
        let detail =
            obstacle.unwrap_or_else(|| match (subject.process, subject.group.processes.as_slice()) {
                (Some(process), _) => format!("Process {} of {}", process.id.number, subject.group.name),
                (None, [only]) => format!("One process of yours, number {}", only.id.number),
                (None, all) => format!("{} of yours", count(all.len(), "process")),
            });
        Bar::new(subject.name(), detail).action(self.hold()).action(end)
    }

    fn question(&self, title: String, detail: String, stage: Stage) -> Bar {
        let bar = Bar::new(title, detail);
        let back = |page: &Self| page.processes.take_keyboard();
        match stage {
            Stage::Asked(_) => {
                let end = self.run(move |page| {
                    back(page);
                    page.endings().end();
                });
                let keep = self.run(move |page| {
                    page.endings().keep();
                    back(page);
                });
                bar.action(Action::new("stop", "End", end).danger())
                    .action(Action::new("", "Keep", keep).hint("Leave it as it is (Esc)"))
            }
            Stage::Closing => bar,
            Stage::Stuck => bar
                .action(
                    Action::new("stop", "Force", self.run(|page| page.endings().force())).danger().hint("K"),
                )
                .action(
                    Action::new("", "Wait", self.run(|page| page.endings().wait())).hint("Give it more time"),
                ),
        }
    }
}

/// The program or the process with this key.
fn find<'a>(moment: &'a Moment, wanted: &str) -> Option<Subject<'a>> {
    if let Some(group) = moment.groups.iter().find(|group| key(group) == wanted) {
        return Some(Subject { group, process: None });
    }
    moment.groups.iter().find_map(|group| {
        let process = group.processes.iter().find(|process| process_key(process) == wanted)?;
        Some(Subject { group, process: Some(process) })
    })
}

/// How busy every device is, to find the one that matters.
fn busy(moment: &Moment) -> Vec<(char, f64)> {
    let mut all = vec![(plans::PROCESSOR, moment.processor)];
    if let Some(load) = moment.graphics.first().and_then(|card| card.load) {
        all.push((plans::GRAPHICS, load.busy));
    }
    let disks: f64 = moment.disks.iter().map(|disk| disk.read + disk.written).sum();
    let network: f64 = moment.networks.iter().map(|one| one.received + one.sent).sum();
    // At these speeds, most of the time is spent waiting for them.
    all.extend([(plans::DISKS, disks / 2.6e9), (plans::NETWORK, network / 3.1e8)]);
    all
}

/// "Ryzen 9, Radeon RX", and what a laptop needs without its cable.
fn computer(moment: &Moment) -> String {
    let about = &moment.about;
    let names = std::iter::once(&about.processor.name).chain(about.cards.iter().map(|card| &card.name));
    let power = moment.battery.map(|watts| format!("{} from the battery", words::watts(watts)));
    names.filter(|name| !name.is_empty()).cloned().chain(power).collect::<Vec<_>>().join(", ")
}

/// Why the list is empty.
fn nothing(wish: &Wish, is_known: bool) -> String {
    match () {
        () if !is_known => "Looking at what runs".into(),
        () if !wish.sought.trim().is_empty() => format!("Nothing here is called “{}”", wish.sought.trim()),
        () if wish.is_only_old => "No program runs an old version any more".into(),
        () => "There is nothing to show".into(),
    }
}
