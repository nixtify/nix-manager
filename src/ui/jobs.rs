//! Everything that takes time: reading the system, looking for updates, and the jobs that change something.

use std::{
    cell::{Ref, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Result;
use gtk::{gio, glib, prelude::*};

use super::{
    App, activity,
    data::Data,
    look,
    messages::Notice,
    page::{Page, What},
    widgets::{background, copy_text},
    words,
};
use crate::{
    engine::{
        self,
        ahead::Doubt,
        changed::Changed,
        check::{Check, now},
        explain::{ASK_FOR_HELP, Problem, guarded},
        generations,
        history::{self, End, History, Record, Subject, Task},
        index::Index,
        known,
        lists::Change,
        live::Live,
        lock::Origin,
        place,
        prepare::{self, Order, Prepared},
        preview::{self, Preview},
        profiles, pull,
        recorder::{Ending, Recorder, Ticket},
        redact::{self, Person},
        report,
        root::{self, Done},
        status, storage,
        switches::Values,
        usage::Store,
    },
    util::{Cancel, Cancelled},
};

type Steps = [(&'static str, &'static str)];

/// How often the picture of a job is brought up to date.
const BEAT: Duration = Duration::from_millis(80);
/// How long the end of a job can be seen before the program goes on.
const REST: Duration = Duration::from_millis(1400);
/// The pages that say how much room something takes.
const WEIGHED: [Page; 3] = [Page::Overview, Page::Generations, Page::Storage];
/// How long the program waits for the record of a job. A disk that hangs must not hold up anything else.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long the program stays after a notification that nobody could see the reason for. Most desktops tell only a
/// running program that somebody has clicked, and cannot start it for that.
const LISTENS: Duration = Duration::from_secs(60 * 60);
/// The name of the notification about the last job.
const MESSAGE: &str = "job";

/// A job in progress. The window may come and go while it exists.
pub struct Job {
    pub title: String,
    pub cancel: Cancel,
    pub live: Live,
    /// What came out of it, while that is still shown.
    pub end: RefCell<Option<String>>,
    pub task: Task,
    recorder: Recorder,
    /// The page to go back to.
    from: Page,
    /// Keeps the program alive without a window.
    hold: gio::ApplicationHoldGuard,
}

/// A job that did not work.
pub struct Finished {
    pub title: String,
    pub task: Task,
    pub problem: Problem,
    /// Only unknown for jobs of an older version.
    pub changed: Option<Changed>,
    pub live: Live,
    pub from: Page,
    /// When it ended.
    pub time: i64,
    record: Ticket,
}

/// A job that ended without a window. The program stays for a while, in case somebody clicks on its notification.
pub struct Unseen {
    record: Ticket,
    _hold: gio::ApplicationHoldGuard,
}

impl App {
    pub(super) fn is_working(&self) -> bool {
        self.job.borrow().is_some()
    }

    /// Runs something slow on another thread. It goes on without a window. A large job has a page of its own, a small
    /// one only its place in the sidebar. `then` puts the result in place and says in a few words what it is.
    fn start<T: Send + 'static>(
        self: &Rc<Self>,
        subject: Subject,
        steps: &Steps,
        is_large: bool,
        work: impl FnOnce(&Live, &Cancel) -> Result<T> + Send + 'static,
        then: impl FnOnce(&Rc<Self>, T) -> Notice + 'static,
    ) {
        if self.is_working() {
            return;
        }
        self.stop_looking_ahead();
        let (cancel, live) = (Cancel::default(), Live::new(steps));
        self.hush_all();
        let before = self.put_away();
        let from = match self.page.get() {
            // Another try goes back to where the first one came from.
            Page::Activity => before.unwrap_or(Page::Overview),
            page => page,
        };
        let recorder = Recorder::start(History::open(), subject.clone(), &live);
        self.job.replace(Some(Job {
            title: subject.title,
            cancel: cancel.clone(),
            live: live.clone(),
            end: RefCell::default(),
            task: subject.task,
            recorder,
            from,
            hold: self.gtk.hold(),
        }));
        if is_large {
            self.go(Page::Activity);
        } else {
            self.changed(What::JOB);
        }
        let app = Rc::downgrade(self);
        glib::timeout_add_local(BEAT, move || {
            let Some(app) = app.upgrade().filter(|app| app.is_working()) else {
                return glib::ControlFlow::Break;
            };
            app.update_spot();
            activity::update(&app);
            app.show_bar();
            glib::ControlFlow::Continue
        });
        let (sender, receiver) = async_channel::bounded(1);
        {
            let live = live.clone();
            std::thread::spawn(move || {
                let result = guarded(|| work(&live, &cancel));
                live.finish(result.is_ok());
                let _ = sender.send_blocking(result);
            });
        }
        let app = Rc::clone(self);
        glib::spawn_future_local(async move {
            let Ok(result) = receiver.recv().await else { return };
            let ending = app.ending(result.map(|value| then(&app, value)));
            let written = app.job.borrow().as_ref().map(|job| job.recorder.end(ending.clone()));
            if ending.end == End::Worked {
                app.rest(&ending.text).await;
            }
            let (Some(job), Some(written)) = (app.job.take(), written) else { return };
            app.finish(job, ending, written);
        });
    }

    fn ending(&self, result: Result<Notice>) -> Ending {
        let job = self.job.borrow();
        let changed = job.as_ref().map_or(Changed::Unknown, |job| job.recorder.changed());
        let failed = |end: End, problem: Problem| Ending {
            end,
            text: problem.title.clone(),
            is_bad: true,
            problem: Some(problem),
            changed,
            is_seen: false,
        };
        match result {
            Ok(notice) => Ending {
                end: End::Worked,
                text: notice.text,
                is_bad: notice.bad,
                problem: None,
                changed,
                is_seen: self.has_window() && !self.quitting.get(),
            },
            Err(error) if !error.is::<Cancelled>() => failed(End::Failed, Problem::of(&error)),
            // Nobody asked for that.
            Err(_) if self.is_shut_down.get() => failed(End::CutOff, history::interruption(changed)),
            Err(_) => Ending {
                end: End::Stopped,
                text: match job.as_ref().map(|job| job.live.lock().received) {
                    // Cleaning up goes on piece by piece.
                    Some(freed) if changed == Changed::Store && freed > 0 => {
                        format!("Stopped. {} are free already", words::size(freed))
                    }
                    _ => format!("Stopped. {}", changed.sentence().trim_end_matches('.')),
                },
                is_bad: changed == Changed::Unknown,
                problem: None,
                changed,
                is_seen: true,
            },
        }
    }

    /// Shows for a moment that everything is done, if somebody is looking.
    async fn rest(self: &Rc<Self>, text: &str) {
        if let Some(job) = &*self.job.borrow() {
            job.end.replace(Some(text.into()));
        }
        activity::update(self);
        self.show_bar();
        let start = Instant::now();
        while start.elapsed() < REST
            && look().animations
            && !self.quitting.get()
            && self.page.get() == Page::Activity
            && self.is_visible()
        {
            glib::timeout_future(BEAT).await;
        }
    }

    fn finish(self: &Rc<Self>, job: Job, ending: Ending, written: async_channel::Receiver<()>) {
        let has_step = |name: &str| job.live.lock().steps.iter().any(|step| step.name == name);
        let is_on_page = self.page.get() == Page::Activity;
        let has_worked = ending.end == End::Worked;
        // A new system waits on that page for an answer. A switch is best seen on the Overview.
        let waits = has_worked && has_step(prepare::COMPARE) && self.data.borrow().prepared.is_some();
        let to = if has_worked && has_step(prepare::SWITCH) { Page::Overview } else { job.from };
        let notice = Notice { text: ending.text, bad: ending.is_bad };
        let message = (!self.is_focused() && !notice.text.is_empty()).then(|| message(&notice, &job.title));
        let record = job.recorder.ticket;
        if has_worked && !notice.bad {
            self.show_done(&job.task);
        }
        if job.task == Task::CleanUp {
            // One that was stopped has deleted something as well.
            self.choices.borrow_mut().let_go.clear();
            self.weigh_again();
        }
        if let Some(problem) = ending.problem {
            self.finished.replace(Some(Finished {
                title: job.title,
                task: job.task,
                problem,
                changed: Some(ending.changed),
                live: job.live,
                from: job.from,
                time: now(),
                record: record.clone(),
            }));
        }
        let stays = is_on_page && (waits || self.finished.borrow().is_some());
        // A failure has a page of its own, and its place says so until somebody has seen it.
        if !stays && self.finished.borrow().is_none() {
            self.tell(notice.text, notice.bad);
        }
        glib::spawn_future_local(Rc::clone(self).let_go(job.hold, record, written, message));
        if self.quitting.get() {
            return;
        }
        if is_on_page && !stays {
            self.go(to)
        } else {
            self.refresh()
        }
        self.load(false);
    }

    /// Lets the program end after a job, but only once the record is on the disk. The notification leads to it.
    async fn let_go(
        self: Rc<Self>,
        hold: gio::ApplicationHoldGuard,
        record: Ticket,
        written: async_channel::Receiver<()>,
        message: Option<gio::Notification>,
    ) {
        let _ = glib::future_with_timeout(PATIENCE, written.recv()).await;
        if let Some(message) = message {
            let number = record.number().unwrap_or_default().to_variant();
            message.set_default_action_and_target_value("app.show-job", Some(&number));
            self.gtk.send_notification(Some(MESSAGE), &message);
            if !self.has_window() {
                self.listen(record, hold);
            }
        }
        if self.quitting.get() {
            self.gtk.quit();
        }
    }

    /// Stays for somebody who clicks on the notification.
    fn listen(self: &Rc<Self>, record: Ticket, hold: gio::ApplicationHoldGuard) {
        self.unseen.replace(Some(Unseen { record: record.clone(), _hold: hold }));
        let app = Rc::clone(self);
        glib::timeout_add_local_once(LISTENS, move || {
            if app.unseen.borrow().as_ref().is_some_and(|unseen| unseen.record.is(&record)) {
                app.unseen.take();
            }
        });
    }

    pub(super) fn stop(self: &Rc<Self>) {
        if let Some(job) = &*self.job.borrow() {
            job.cancel.cancel();
            job.live.now("Stopping");
            job.live.lock().silence = Default::default();
        }
        self.update_spot();
    }

    // Looking back

    /// Shows how the last jobs ended, if there was no window at that time or somebody has not closed the failure yet.
    pub(super) fn look_back(self: &Rc<Self>) {
        let app = Rc::clone(self);
        background(
            || {
                engine::pick_up();
                let history = History::open();
                let missed = history.missed();
                let failure = missed.iter().find(|record| record.is_failure()).cloned();
                // Everything else is told only once.
                for record in missed.iter().filter(|record| Some(*record) != failure.as_ref()) {
                    let _ = history.see(record.number);
                }
                let last = missed.into_iter().next().filter(|record| !record.is_failure());
                Ok((last, failure.map(|record| (history.picture(&record), record))))
            },
            move |result| {
                let (last, failure) = match result {
                    Ok(found) => found,
                    Err(error) => {
                        return app.tell(format!("The last job cannot be shown: {error}"), true);
                    }
                };
                if let Some(record) = last {
                    app.tell(record.text, record.is_bad);
                }
                // Somebody who was faster than this has something newer to look at.
                if let Some((live, record)) = failure
                    && !app.is_working()
                    && app.finished.borrow().is_none()
                {
                    // Who asked for a page gets that page.
                    let is_free = app.page.get() == Page::ALL[0];
                    app.show_again(record, live);
                    if is_free { app.go(Page::Activity) } else { app.refresh() }
                }
            },
        );
    }

    /// Puts a job that did not work back in place, as if it had ended just now.
    fn show_again(&self, record: Record, live: Live) {
        self.finished.replace(Some(Finished {
            title: record.subject.title,
            task: record.subject.task,
            problem: record.problem.unwrap_or_else(|| Problem::new("It did not work", ASK_FOR_HELP)),
            changed: record.changed,
            live,
            from: Page::Overview,
            time: record.ended,
            record: record.number.into(),
        }));
    }

    /// Opens the window at a job, because somebody clicked on its notification.
    pub(super) fn show_job(self: &Rc<Self>, number: u32) {
        let is_it = |record: &Ticket| record.number() == Some(number);
        if self.is_working() || self.finished.borrow().as_ref().is_some_and(|one| is_it(&one.record)) {
            self.show_page(Page::Activity);
            return;
        }
        if self.unseen.borrow().as_ref().is_some_and(|unseen| is_it(&unseen.record)) {
            // It is on the page that would be shown anyway.
            self.show_page(self.page.get());
            return;
        }
        let (app, hold) = (Rc::clone(self), self.gtk.hold());
        background(
            move || {
                let history = History::open();
                let Some(record) = history.read(number) else { return Ok(None) };
                let live = record.is_failure().then(|| history.picture(&record));
                if live.is_none() {
                    let _ = history.see(number);
                }
                Ok(Some((record, live, Prepared::recall().is_some())))
            },
            move |found| {
                match found.unwrap_or_default() {
                    Some((record, Some(live), _)) => {
                        app.show_again(record, live);
                        app.show_page(Page::Activity);
                    }
                    // The new system waits there for an answer.
                    Some((_, None, true)) => app.show_page(Page::Activity),
                    Some((record, None, false)) => {
                        app.show_page(app.page.get());
                        app.tell(record.text, record.is_bad);
                    }
                    None => app.show_page(app.page.get()),
                }
                drop(hold);
            },
        );
    }

    /// Opens a page in the window that is there, or in a new one.
    fn show_page(self: &Rc<Self>, page: Page) {
        self.show();
        self.go(page);
    }

    /// Somebody can see the window now, and with it how the last job ended.
    pub(super) fn is_seen_now(&self) {
        self.gtk.withdraw_notification(MESSAGE);
        // A failure stays until somebody closes it.
        if let Some(unseen) = self.unseen.take()
            && self.finished.borrow().is_none()
        {
            self.see(unseen.record);
        }
    }

    /// Closes a job that did not work for good. The answer is the page that it was started from.
    pub(super) fn put_away(&self) -> Option<Page> {
        let finished = self.finished.take()?;
        self.see(finished.record);
        Some(finished.from)
    }

    fn see(&self, record: Ticket) {
        let hold = self.gtk.hold();
        background(
            move || Ok(record.number().map(|number| History::open().see(number))),
            // Not before it is written down.
            move |_| drop(hold),
        );
    }

    /// Copies everything about the job that did not work, for somebody who helps.
    pub(super) fn copy_report(self: &Rc<Self>) {
        let Some((record, short)) = self.finished.borrow().as_ref().map(|finished| {
            let Finished { title, problem, .. } = finished;
            (
                finished.record.clone(),
                [title, &problem.title, &problem.text(), "", &problem.excerpt].join("\n"),
            )
        }) else {
            return;
        };
        let app = Rc::clone(self);
        background(
            move || {
                let (history, person) = (History::open(), Person::here());
                Ok(match record.number().and_then(|number| history.read(number)) {
                    Some(record) => report::write(&history, &record, &person),
                    None => redact::private(&short, &person),
                })
            },
            move |text: Result<String>| match text {
                Ok(text) => {
                    copy_text(&text);
                    app.tell("Copied. Names, addresses and passwords are left out", false);
                }
                Err(error) => app.tell(format!("The report cannot be written: {error}"), true),
            },
        );
    }

    /// Does once more what a job was for.
    pub(super) fn again(self: &Rc<Self>, task: Task) {
        match task {
            Task::Prepare { updates, switches, programs, despite } => {
                self.prepare_despite(updates, switches, programs, despite);
            }
            Task::Activate { system, now } => self.activate_again(&system, now),
            Task::GoTo { number, now } => self.go_to(number, now),
            Task::Delete { numbers } => self.delete(numbers),
            Task::CleanUp => self.clean_up(),
            Task::Optimise => self.optimise(),
            Task::Pull => self.pull(),
            Task::AddProgram { attribute, allows_unfree } => self.add_program(&attribute, allows_unfree),
            Task::RemoveProgram { name } => self.remove_program(&name),
            Task::UpdatePrograms { names } => self.update_programs(names),
            Task::RestorePrograms { number } => self.restore_programs(number),
            Task::SetSplash { name } => self.set_splash(&name),
            // The page for the dots comes next.
            Task::Dots(_) | Task::Unknown => {}
        }
    }

    /// A system that did not take over completely is a generation already and does not wait any more.
    fn activate_again(self: &Rc<Self>, system: &str, now: bool) {
        let (prepared, number) = {
            let data = self.data.borrow();
            let generation = data.generations.iter().find(|one| one.path == system);
            let prepared = data.prepared.clone().filter(|prepared| prepared.system == system);
            (prepared, generation.map(|one| one.number))
        };
        match (prepared, number) {
            (Some(prepared), _) => self.activate(prepared, now),
            (None, Some(number)) => self.go_to(number, now),
            (None, None) => self.tell("This system is not there any more. Build it again", true),
        }
    }

    // Reading

    /// Reads everything that can be read quickly. At the start, it may also look for updates.
    pub(super) fn load(self: &Rc<Self>, may_check: bool) {
        if self.busy.loading.replace(true) {
            // What is being read now can be from before the change that somebody asks for.
            self.busy.load_again.set(true);
            return;
        }
        let settings = self.settings.borrow().clone();
        let app = Rc::clone(self);
        let is_start = !self.data.borrow().is_loaded;
        background(
            move || {
                let left = engine::pick_up();
                Ok((Data::load(&settings), left.filter(|_| is_start)))
            },
            move |result| {
                app.busy.loading.set(false);
                let (data, left) = match result {
                    Ok(found) => found,
                    Err(error) => {
                        return app.tell(format!("The state of the system cannot be read: {error}"), true);
                    }
                };
                app.put(data);
                if app.busy.load_again.take() {
                    app.load(may_check);
                    return;
                }
                if let Some(left) = left {
                    app.tell(left, true);
                }
                let wants_check = {
                    let data = app.data.borrow();
                    app.settings.borrow().updates.check && !data.check.is_fresh() && !data.inputs.is_empty()
                };
                if may_check && wants_check {
                    app.check();
                } else {
                    app.look_ahead();
                }
            },
        );
    }

    fn put(self: &Rc<Self>, mut data: Data) {
        if self.data.borrow().is_loaded {
            // The file has it only for the next start, and can be older than what is known here.
            data.usage = self.data.borrow().usage.clone();
        }
        let running = |data: &Data| data.running().map(|one| one.path.clone());
        let is_other_system = running(&data) != running(&self.data.borrow());
        if is_other_system {
            self.slow.borrow_mut().installed = None;
            self.preview.replace(None);
        }
        if data.generations != self.data.borrow().generations {
            self.slow.borrow_mut().store = None;
            self.differences.borrow_mut().clear();
            let exists = |number: &u32| data.generations.iter().any(|one| one.number == *number);
            self.choices.borrow_mut().marked.retain(exists);
        }
        self.data.replace(data);
        self.refresh();
    }

    /// Asks all sources for their newest version.
    pub(super) fn check(self: &Rc<Self>) {
        if self.busy.checking.replace(true) {
            return;
        }
        self.stop_looking_ahead();
        self.refresh();
        let (place, mut origins, channels) = {
            let data = self.data.borrow();
            let origins: Vec<Origin> = data.watched().map(|input| input.origin.clone()).collect();
            let channels = data.channels(&self.settings.borrow().programs.address());
            (data.place.clone(), origins, channels)
        };
        origins.extend(self.data.borrow().programs.iter().map(|one| one.origin.clone()));
        let app = Rc::clone(self);
        background(
            move || {
                std::thread::scope(|scope| {
                    let commits = scope.spawn(|| place.as_ref().map_or(Ok(()), pull::fetch));
                    // The lists take the longest, and everything else can be shown without them.
                    let check = Check::run(&origins);
                    let commits = commits.join().unwrap_or(Ok(()));
                    Ok((check, channels, commits))
                })
            },
            move |result| {
                let (check, channels, commits) = match result {
                    Ok(found) => found,
                    Err(error) => {
                        app.busy.checking.set(false);
                        app.tell(format!("Nobody could be asked: {error}"), true);
                        app.refresh();
                        return;
                    }
                };
                if !check.has_answers() && !check.failed.is_empty() {
                    app.busy.checking.set(false);
                    app.tell("No answer from any source. Is there a connection to the internet?", true);
                    app.load(false);
                    return;
                }
                if let Err(error) = commits {
                    let title = Problem::of(&error).title;
                    app.tell(
                        format!("Whether your configuration has new commits is not known. {title}"),
                        false,
                    );
                }
                app.fetch_lists(channels);
            },
        );
    }

    fn fetch_lists(self: &Rc<Self>, channels: Vec<String>) {
        self.busy.checking.set(false);
        self.load(false);
        let app = Rc::clone(self);
        background(
            move || {
                // One that does not work does not keep the others from it.
                let results: Vec<Result<()>> =
                    channels.iter().map(|channel| Index::update(channel).map(drop)).collect();
                results.into_iter().collect::<Result<()>>()
            },
            // What is new for the programs depends on these lists, and so does the guess.
            move |result| {
                app.slow.borrow_mut().index = None;
                app.forget_guess();
                if let Err(error) = result {
                    let title = Problem::of(&error).title;
                    app.tell(format!("The list of packages is an old one. {title}"), false);
                }
                app.load(false);
            },
        );
    }

    /// The sources that the next update takes, each with its new revision.
    pub(super) fn chosen_updates(&self) -> BTreeMap<String, String> {
        let choices = self.choices.borrow();
        self.data.borrow().news().into_iter().filter(|(name, _)| !choices.left_out.contains(name)).collect()
    }

    /// What is known about the update as it is chosen right now. While somebody ticks sources, what was known before
    /// stays in `preview` until there is something newer.
    pub(super) fn fitting_preview(&self) -> Option<Ref<'_, Preview>> {
        let updates = self.chosen_updates();
        let fits = |preview: &&Preview| preview.updates == updates;
        Ref::filter_map(self.preview.borrow(), |preview| preview.as_ref().filter(fits)).ok()
    }

    /// Finds out which packages the chosen update brings: at once as a guess, and then exactly.
    pub(super) fn look_ahead(self: &Rc<Self>) {
        let updates = self.chosen_updates();
        if self.fitting_preview().is_some() {
            return;
        }
        self.stop_looking_ahead();
        self.busy.problem.replace(None);
        if updates.is_empty() || self.is_working() {
            self.preview.replace(None);
            self.changed_on(&[Page::Overview, Page::Updates], What::PREVIEW);
            return;
        }
        let nothing = |updates: &BTreeMap<String, String>, error: &anyhow::Error| Preview {
            updates: updates.clone(),
            trouble: Some(Problem::of(error)),
            ..Preview::default()
        };
        let inputs = self.data.borrow().inputs.clone();
        let installed = self.slow.borrow().installed.clone();
        let app = Rc::clone(self);
        let wanted = updates.clone();
        background(
            move || {
                let installed = match installed {
                    Some(installed) => installed,
                    None => Arc::new(preview::installed()?),
                };
                let guess = preview::guess(&installed, &inputs, &updates);
                let guess = guess.unwrap_or_else(|error| nothing(&updates, &error));
                Ok((Some(installed), guess))
            },
            move |result| {
                // Nix can work it out, even if there is nothing to guess from.
                let (installed, guess) = result.unwrap_or_else(|error| (None, nothing(&wanted, &error)));
                app.slow.borrow_mut().installed = installed;
                if app.chosen_updates() != wanted {
                    app.look_ahead();
                    return;
                }
                app.show_preview(guess);
                app.changed_on(&[Page::Overview, Page::Updates], What::PREVIEW);
                if app.settings.borrow().updates.exact {
                    app.look_closer();
                }
            },
        );
    }

    /// There are newer lists of packages, so it is worth to guess again.
    fn forget_guess(&self) {
        let mut preview = self.preview.borrow_mut();
        if let Some(guess) = preview.as_mut().filter(|preview| preview.exact.is_none()) {
            guess.updates.clear();
        }
    }

    fn show_preview(&self, preview: Preview) {
        let is_whole = preview.updates.len() == self.data.borrow().news().len();
        if is_whole && (preview.exact.is_some() || !preview.changes.list.is_empty()) {
            status::remember(&preview.updates, preview.changes.list.len());
        }
        self.preview.replace(Some(preview));
    }

    /// Lets Nix work out the exact list.
    pub(super) fn look_closer(self: &Rc<Self>) {
        let updates = self.chosen_updates();
        let Some(place) = self.data.borrow().place.clone() else { return };
        let installed = self.slow.borrow().installed.clone();
        let is_known = self.fitting_preview().is_some_and(|preview| preview.exact.is_some());
        if is_known || updates.is_empty() || self.is_working() || self.busy.ahead.borrow().is_some() {
            return;
        }
        let cancel = Cancel::default();
        self.busy.ahead.replace(Some(cancel.clone()));
        self.changed_on(&[Page::Updates], What::PREVIEW);
        let app = Rc::clone(self);
        let (wanted, stopped) = (updates.clone(), cancel.clone());
        let guess = self.fitting_preview().map(|preview| preview.clone()).unwrap_or_default();
        background(
            move || {
                let installed = installed.map_or_else(|| preview::installed().map(Arc::new), Ok)?;
                let mut exact = preview::exact(&place, &installed, &updates, &Live::default(), &cancel)?;
                exact.add_what_is_here(&guess);
                Ok(exact)
            },
            move |result| {
                if stopped.is_cancelled() {
                    return;
                }
                app.busy.ahead.replace(None);
                if app.chosen_updates() == wanted {
                    match result {
                        Ok(exact) => app.show_preview(exact),
                        // The update would fail in the same way, so it is good to know that early.
                        Err(error) => {
                            app.busy.problem.replace(Some(Problem::of(&error)));
                        }
                    }
                }
                app.changed_on(&[Page::Overview, Page::Updates], What::PREVIEW);
            },
        );
    }

    pub(super) fn is_looking_closer(&self) -> bool {
        self.busy.ahead.borrow().is_some()
    }

    pub(super) fn stop_looking_ahead(&self) {
        if let Some(cancel) = self.busy.ahead.take() {
            cancel.cancel();
        }
    }

    /// Reads the whole store, to know what takes how much room.
    pub(super) fn weigh(self: &Rc<Self>) {
        if !self.data.borrow().is_loaded
            || self.slow.borrow().store.is_some()
            || self.busy.weighing.replace(true)
        {
            return;
        }
        let list = self.data.borrow().generations.clone();
        self.weigh_with(move || Store::read(&list));
    }

    /// The same for a store of which is known what is different, which only takes a moment.
    pub(super) fn weigh_changed(self: &Rc<Self>, change: impl FnOnce(&Store) -> Store + Send + 'static) {
        let store = self.slow.borrow().store.clone();
        match store {
            Some(store) if !self.busy.weighing.replace(true) => self.weigh_with(move || Ok(change(&store))),
            _ => self.weigh_again(),
        }
    }

    fn weigh_with(self: &Rc<Self>, find: impl FnOnce() -> Result<Store> + Send + 'static) {
        self.busy.unreadable.replace(None);
        self.changed_on(&WEIGHED, What::DATA);
        let before = self.data.borrow().usage.before;
        let app = Rc::clone(self);
        background(
            move || {
                let store = find()?;
                let mut usage = store.usage();
                usage.follow(before);
                let _ = place::remember(&place::cache("usage.json"), &usage);
                Ok((Arc::new(store), usage))
            },
            move |result| {
                app.busy.weighing.set(false);
                if app.busy.is_outdated.take() {
                    return app.weigh_again();
                }
                match result {
                    Ok((store, usage)) => {
                        app.slow.borrow_mut().store = Some(store);
                        app.data.borrow_mut().usage = usage;
                    }
                    Err(error) => _ = app.busy.unreadable.replace(Some(Problem::of(&error))),
                }
                app.changed_on(&WEIGHED, What::DATA);
            },
        );
    }

    /// The store has changed, so what was known about it is old.
    pub(super) fn weigh_again(self: &Rc<Self>) {
        self.slow.borrow_mut().store = None;
        self.busy.is_outdated.set(self.busy.weighing.get());
        self.weigh();
    }

    // Changing

    /// Builds a new system with these changes and those of one that still waits. The running one stays until somebody
    /// switches.
    pub(super) fn prepare(
        self: &Rc<Self>,
        updates: BTreeMap<String, String>,
        switches: Values,
        programs: Vec<Change>,
    ) {
        self.prepare_despite(updates, switches, programs, Vec::new());
    }

    /// The same, for somebody who has seen what speaks against it and wants it anyway.
    fn prepare_despite(
        self: &Rc<Self>,
        updates: BTreeMap<String, String>,
        switches: Values,
        programs: Vec<Change>,
        despite: Vec<Doubt>,
    ) {
        let Some(place) = self.data.borrow().place.clone() else { return };
        let mut order = Order { place, updates, switches, programs };
        if let Some(waiting) = &self.data.borrow().prepared {
            order.include(waiting);
        }
        let title: String = match (order.updates.len(), order.switches.len() + order.programs.len()) {
            (0, 0) => "Building your configuration".into(),
            (0, count) => format!("Applying {}", words::count(count, "change")),
            (count, _) => format!("Updating {}", words::count(count, "source")),
        };
        let sources = {
            let data = self.data.borrow();
            let before = |name: &str| data.inputs.iter().find(|input| input.name == name);
            let before = |name: &str| before(name).map_or_else(String::new, |input| input.revision.clone());
            let sources = order.updates.iter();
            sources.map(|(name, revision)| (name.clone(), before(name), revision.clone())).collect()
        };
        let task = Task::Prepare {
            updates: order.updates.clone(),
            switches: order.switches.clone(),
            programs: order.programs.clone(),
            despite: despite.clone(),
        };
        let switches = order.switches.clone();
        self.start(
            Subject { title, task, sources },
            &prepare::STEPS,
            true,
            move |live, cancel| {
                prepare::prepare(&order, &|question| despite.contains(&question.doubt), live, cancel)
            },
            move |app, prepared| {
                // What somebody chose in the meantime still waits.
                app.choices.borrow_mut().draft.retain(|key, value| switches.get(key) != Some(value));
                let text = if prepared.is_same { "Nothing changes" } else { "The new system is ready" };
                let mut data = app.data.borrow_mut();
                (data.prepared, data.is_current) = (Some(prepared), true);
                text.into()
            },
        );
    }

    /// Lets the system that was built take over.
    pub(super) fn activate(self: &Rc<Self>, prepared: Prepared, now: bool) {
        let title = if now { "Switching to the new system" } else { "Preparing the next start" };
        let task = Task::Activate { system: prepared.system.clone(), now };
        self.with_password(
            Subject { title: title.into(), task, sources: prepared.sources() },
            &prepare::SWITCH_STEPS,
            true,
            move |live, cancel, ready| prepared.activate(now, live, cancel, ready),
            move |app, done| {
                app.data.borrow_mut().prepared = None;
                app.weigh_again();
                after_switch(&done, now)
            },
        );
    }

    /// Goes to another generation.
    pub(super) fn go_to(self: &Rc<Self>, number: u32, now: bool) {
        let action = if now { "switch" } else { "boot" };
        self.with_password(
            Subject::new(format!("Going to generation {number}"), Task::GoTo { number, now }),
            &prepare::SWITCH_STEPS,
            true,
            move |live, cancel, ready| {
                live.step(prepare::PASSWORD, "Waiting for the password");
                let ready = || {
                    live.step(prepare::SWITCH, "Getting ready");
                    ready();
                };
                root::run(&["generation", &number.to_string(), action], live, cancel, ready, || Ok(()))
            },
            move |_, done| after_switch(&done, now),
        );
    }

    /// Deletes generations, and if wanted also everything that nothing needs any more.
    pub(super) fn delete(self: &Rc<Self>, numbers: Vec<u32>) {
        let count = numbers.len();
        let task = Task::Delete { numbers: numbers.clone() };
        self.with_password(
            Subject::new(format!("Removing {}", words::count(count, "generation")), task),
            &storage::REMOVE_STEPS,
            false,
            move |live, cancel, ready| storage::delete(&numbers, live, cancel, ready),
            move |app, ()| {
                app.choices.borrow_mut().marked.clear();
                app.weigh_again();
                let removed = words::count(count, "generation");
                format!("Removed {removed}. “Clean up” on the page Storage gives the room back").into()
            },
        );
    }

    /// Like `start`, for something that needs admin rights. The window makes room for the question.
    fn with_password<T: Send + 'static>(
        self: &Rc<Self>,
        subject: Subject,
        steps: &Steps,
        is_large: bool,
        work: impl FnOnce(&Live, &Cancel, &dyn Fn()) -> Result<T> + Send + 'static,
        then: impl FnOnce(&Rc<Self>, T) -> Notice + 'static,
    ) {
        if self.is_working() {
            return;
        }
        let (sender, receiver) = async_channel::bounded::<()>(1);
        self.start(
            subject,
            steps,
            is_large,
            move |live, cancel| {
                work(live, cancel, &|| {
                    let _ = sender.try_send(());
                })
            },
            then,
        );
        let come_back = self.step_aside();
        glib::spawn_future_local(async move {
            // Without an answer the other end is gone, which means the same here.
            let _ = receiver.recv().await;
            come_back();
        });
    }

    pub(super) fn discard(self: &Rc<Self>) {
        let Some(prepared) = self.data.borrow_mut().prepared.take() else { return };
        self.put_away();
        let app = Rc::clone(self);
        background(
            move || prepared.discard(),
            move |result| {
                match result {
                    Ok(others) if others.is_empty() => {
                        app.tell("Discarded. Your system stays as it is", false);
                    }
                    Ok(others) => {
                        let names = known::names(&others);
                        app.tell(
                            format!("Discarded, but {names} has other changes and stays as it is"),
                            true,
                        );
                    }
                    Err(error) => app.tell(format!("{error:#}"), true),
                }
                app.load(false);
            },
        );
        if self.page.get() == Page::Activity {
            self.go(Page::Updates);
        }
    }

    /// A build that turned out to be the same system only has to be written down.
    pub(super) fn keep(self: &Rc<Self>) {
        let Some(prepared) = self.data.borrow_mut().prepared.take() else { return };
        self.put_away();
        let app = Rc::clone(self);
        let text =
            if prepared.updated.is_empty() { "Nothing had to change" } else { "The new sources are kept" };
        background(
            move || prepared.keep(),
            move |result| {
                match result {
                    Ok(()) => app.tell(text, false),
                    Err(error) => app.tell(format!("{error:#}"), true),
                }
                app.load(false);
            },
        );
        self.go(Page::Overview);
    }

    pub(super) fn clean_up(self: &Rc<Self>) {
        let expected = self.data.borrow().usage.free;
        self.start(
            Subject::new("Cleaning up", Task::CleanUp),
            &storage::CLEAN_STEPS,
            true,
            move |live, cancel| storage::collect(expected, live, cancel),
            |app, freed| {
                app.data.borrow_mut().usage.clean();
                if freed == 0 {
                    "There was nothing to clean up".into()
                } else {
                    format!("Freed {}", words::size(freed)).into()
                }
            },
        );
    }

    pub(super) fn optimise(self: &Rc<Self>) {
        self.start(
            Subject::new("Linking files that are the same", Task::Optimise),
            &storage::OPTIMISE_STEPS,
            true,
            storage::optimise,
            |app, freed| {
                app.weigh_again();
                if freed < 1_000_000 {
                    "Every file is already there only once".into()
                } else {
                    format!("Freed {}", words::size(freed)).into()
                }
            },
        );
    }

    pub(super) fn pull(self: &Rc<Self>) {
        let Some(place) = self.data.borrow().place.clone() else { return };
        self.start(
            Subject::new("Getting the new commits", Task::Pull),
            &[("Get", "download")],
            false,
            move |live, _| {
                live.step("Get", "Getting the new commits");
                pull::pull(&place, live)
            },
            |app, count| {
                app.preview.replace(None);
                format!("{} arrived. Build the system to use what is new", words::count(count, "commit"))
                    .into()
            },
        );
    }

    pub(super) fn add_program(self: &Rc<Self>, attribute: &str, allows_unfree: bool) {
        let source = self.settings.borrow().programs.address();
        let (name, wanted) = (attribute.to_string(), attribute.to_string());
        let task = Task::AddProgram { attribute: attribute.into(), allows_unfree };
        self.start(
            Subject::new(format!("Installing {attribute}"), task),
            &profiles::STEPS,
            false,
            move |live, cancel| profiles::add(&source, &wanted, allows_unfree, live, cancel),
            move |_, ()| format!("{name} is installed").into(),
        );
    }

    pub(super) fn remove_program(self: &Rc<Self>, name: &str) {
        let (gone, wanted) = (name.to_string(), name.to_string());
        self.start(
            Subject::new(format!("Removing {name}"), Task::RemoveProgram { name: name.into() }),
            &profiles::STEPS,
            false,
            move |live, cancel| profiles::remove(&wanted, live, cancel),
            move |_, ()| format!("{gone} is gone").into(),
        );
    }

    pub(super) fn update_programs(self: &Rc<Self>, names: Vec<String>) {
        let count = names.len();
        let task = Task::UpdatePrograms { names: names.clone() };
        self.start(
            Subject::new(format!("Updating {}", words::count(count, "program")), task),
            &profiles::STEPS,
            false,
            move |live, cancel| {
                let updated = profiles::upgrade(&names, live, cancel)?;
                Ok(profiles::outcome(&names, &updated))
            },
            |_, outcome| outcome.into(),
        );
    }

    pub(super) fn restore_programs(self: &Rc<Self>, number: u32) {
        self.start(
            Subject::new(format!("Going back to version {number}"), Task::RestorePrograms { number }),
            &profiles::STEPS,
            false,
            move |live, cancel| profiles::go_back(number, live, cancel),
            move |_, ()| format!("Your programs are as in version {number} again").into(),
        );
    }

    pub(super) fn set_splash(self: &Rc<Self>, name: &str) {
        let wanted = name.to_string();
        let text = format!("The next start shows “{name}”");
        self.with_password(
            Subject::new("Changing the boot splash", Task::SetSplash { name: name.into() }),
            &prepare::SWITCH_STEPS,
            false,
            move |live, cancel, ready| {
                live.step(prepare::PASSWORD, "Waiting for the password");
                root::run(&["splash", &wanted], live, cancel, ready, || Ok(()))
            },
            move |_, _| text.into(),
        );
    }

    pub(super) fn restart(self: &Rc<Self>) {
        let app = Rc::clone(self);
        background(
            || {
                let mut command = std::process::Command::new("systemctl");
                command.arg("reboot");
                crate::engine::run::read(command)
            },
            move |result| {
                if let Err(error) = result {
                    app.tell(format!("Cannot restart: {error}"), true);
                }
            },
        );
    }
}

/// A failure is worth more attention than anything else that this program has to say. Most desktops know only three
/// levels, and anything below this one is the same to them as a success.
fn message(notice: &Notice, title: &str) -> gio::Notification {
    let message = gio::Notification::new(&notice.text);
    if notice.bad {
        message.set_body(Some(title));
        message.set_priority(gio::NotificationPriority::Urgent);
    }
    message
}

fn after_switch(done: &Done, now: bool) -> Notice {
    let has_switched = now && !done.needs_restart;
    if has_switched && !done.failed.is_empty() {
        let text = format!("Switched, but this did not start: {}", done.failed.join(", "));
        return Notice { text, bad: true };
    }
    match has_switched {
        true if generations::needs_restart(generations::RUNNING) => "Done. A restart brings the last part",
        true => "Your new system is running",
        false => "Done. The next start brings the new system",
    }
    .into()
}
