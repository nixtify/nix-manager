//! Everything that takes time: reading the system, looking for updates, and the jobs that change something.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Result;
use gtk::{gio, glib, prelude::*};

use super::{App, Notice, Page, activity, data::Data, look, widgets::background, words};
use crate::{
    engine::{
        check::Check,
        explain::Problem,
        generations,
        index::Index,
        live::Live,
        lock::Origin,
        place,
        prepare::{self, Order, Prepared},
        preview::{self, Preview},
        profiles, pull,
        root::{self, Done},
        status,
        storage::{self, Store},
        switches::Values,
    },
    util::Cancel,
};

/// Starts a job once more, after it did not work.
pub type Again = Rc<dyn Fn(&Rc<App>)>;
type Steps = [(&'static str, &'static str)];

/// How often the picture of a job is brought up to date.
const BEAT: Duration = Duration::from_millis(80);
/// How long the end of a job can be seen before the program goes on.
const REST: Duration = Duration::from_millis(1400);

/// A job in progress. The window may come and go while it exists.
pub struct Job {
    pub title: String,
    pub cancel: Cancel,
    pub live: Live,
    /// What came out of it, while that is still shown.
    pub end: RefCell<Option<String>>,
    /// The page to go back to.
    from: Page,
    /// Keeps the program alive without a window.
    _hold: gio::ApplicationHoldGuard,
}

/// A job that did not work.
pub struct Finished {
    pub title: String,
    pub problem: Problem,
    pub live: Live,
    pub from: Page,
}

impl App {
    pub(super) fn is_working(&self) -> bool {
        self.job.borrow().is_some()
    }

    /// Runs something slow on another thread. It goes on without a window. A large job has a page of its own, a small
    /// one only the line at the bottom. `then` puts the result in place and says in a few words what it is.
    fn start<T: Send + 'static>(
        self: &Rc<Self>,
        title: &str,
        steps: &Steps,
        is_large: bool,
        work: impl FnOnce(&Live, &Cancel) -> Result<T> + Send + 'static,
        then: impl FnOnce(&Rc<Self>, T) -> Notice + 'static,
    ) {
        if self.is_working() {
            return;
        }
        self.stop_looking_ahead();
        if !is_large {
            // Small ones are one press away on their page.
            self.again.replace(None);
        }
        let (cancel, live) = (Cancel::default(), Live::new(steps));
        self.notice.replace(None);
        let before = self.finished.take().map(|finished| finished.from);
        let from = match self.page.get() {
            // Another try goes back to where the first one came from.
            Page::Activity => before.unwrap_or(Page::Overview),
            page => page,
        };
        self.job.replace(Some(Job {
            title: title.into(),
            cancel: cancel.clone(),
            live: live.clone(),
            end: RefCell::default(),
            from,
            _hold: self.gtk.hold(),
        }));
        if is_large {
            self.go(Page::Activity);
        } else {
            self.refresh();
        }
        let app = Rc::downgrade(self);
        glib::timeout_add_local(BEAT, move || {
            let Some(app) = app.upgrade().filter(|app| app.is_working()) else {
                return glib::ControlFlow::Break;
            };
            app.update_status();
            activity::update(&app);
            glib::ControlFlow::Continue
        });
        let (sender, receiver) = async_channel::bounded(1);
        {
            let live = live.clone();
            std::thread::spawn(move || {
                // A bug in a job must not leave the window waiting forever.
                let result = catch_unwind(AssertUnwindSafe(|| work(&live, &cancel))).unwrap_or_else(|_| {
                    Err(anyhow::anyhow!("This should not have happened. Please report it"))
                });
                live.finish(result.is_ok());
                let _ = sender.send_blocking(result);
            });
        }
        let app = Rc::clone(self);
        glib::spawn_future_local(async move {
            let Ok(result) = receiver.recv().await else { return };
            let result = result.map(|value| then(&app, value));
            if let Ok(notice) = &result {
                app.rest(notice).await;
            }
            let Some(job) = app.job.take() else { return };
            app.finish(job, result);
        });
    }

    /// Shows for a moment that everything is done, if somebody is looking.
    async fn rest(self: &Rc<Self>, notice: &Notice) {
        if let Some(job) = &*self.job.borrow() {
            job.end.replace(Some(notice.text.clone()));
        }
        activity::update(self);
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

    fn finish(self: &Rc<Self>, job: Job, result: Result<Notice>) {
        let was_stopped = job.cancel.is_cancelled() && result.is_err();
        let has_step = |name: &str| job.live.lock().steps.iter().any(|step| step.name == name);
        let is_on_page = self.page.get() == Page::Activity;
        // A new system waits on that page for an answer. A switch is best seen on the Overview.
        let waits = result.is_ok() && has_step(prepare::COMPARE) && self.data.borrow().prepared.is_some();
        let to = if result.is_ok() && has_step(prepare::SWITCH) { Page::Overview } else { job.from };
        let notice = match result {
            Ok(notice) => notice,
            Err(_) if was_stopped => "Stopped. Nothing was changed".into(),
            Err(error) => {
                let problem = Problem::of(&error);
                let notice = Notice { text: problem.title.clone(), bad: true };
                let (title, live) = (job.title, job.live);
                self.finished.replace(Some(Finished { title, problem, live, from: job.from }));
                notice
            }
        };
        if !self.is_focused() && !notice.text.is_empty() {
            self.gtk.send_notification(Some("job"), &gio::Notification::new(&notice.text));
        }
        let stays = is_on_page && (waits || self.finished.borrow().is_some());
        // The page says it better than one line.
        if !stays && !notice.text.is_empty() {
            self.notice.replace(Some(notice));
        }
        if self.quitting.get() {
            self.gtk.quit();
            return;
        }
        if is_on_page && !stays {
            self.go(to)
        } else {
            self.refresh()
        }
        self.load(false);
    }

    pub(super) fn stop(self: &Rc<Self>) {
        if let Some(job) = &*self.job.borrow() {
            job.cancel.cancel();
            job.live.now("Stopping");
        }
        self.update_status();
    }

    // Reading

    /// Reads everything that can be read quickly. At the start, it may also look for updates.
    pub(super) fn load(self: &Rc<Self>, may_check: bool) {
        if self.busy.loading.replace(true) {
            return;
        }
        let settings = self.settings.borrow().clone();
        let app = Rc::clone(self);
        background(
            move || Data::load(&settings),
            move |data| {
                app.busy.loading.set(false);
                app.put(data);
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

    fn put(self: &Rc<Self>, data: Data) {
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
                    let _ = commits.join();
                    (check, channels)
                })
            },
            move |(check, channels)| {
                let is_offline = check.newest.is_empty() && !check.failed.is_empty();
                if is_offline {
                    app.busy.checking.set(false);
                    app.tell("No answer from any source. Is there a connection to the internet?", true);
                    app.refresh();
                    return;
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
                channels.iter().map(|channel| Index::update(channel).map(drop)).collect::<Result<Vec<()>>>()
            },
            // What is new for the programs depends on these lists.
            move |_| app.load(false),
        );
    }

    /// The sources that the next update takes, each with its new revision.
    pub(super) fn chosen_updates(&self) -> BTreeMap<String, String> {
        let choices = self.choices.borrow();
        self.data.borrow().news().into_iter().filter(|(name, _)| !choices.left_out.contains(name)).collect()
    }

    /// Finds out which packages the chosen update brings: at once as a guess, and then exactly.
    pub(super) fn look_ahead(self: &Rc<Self>) {
        let updates = self.chosen_updates();
        if self.preview.borrow().as_ref().is_some_and(|preview| preview.updates == updates) {
            return;
        }
        self.stop_looking_ahead();
        self.busy.problem.replace(None);
        self.preview.replace(None);
        if updates.is_empty() || self.is_working() {
            self.refresh_if(&[Page::Overview, Page::Updates]);
            return;
        }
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
                let nothing = || Preview { updates: updates.clone(), ..Preview::default() };
                anyhow::Ok((installed, guess.unwrap_or_else(|_| nothing())))
            },
            move |result| {
                let Ok((installed, guess)) = result else { return };
                app.slow.borrow_mut().installed = Some(installed);
                if app.chosen_updates() != wanted {
                    app.look_ahead();
                    return;
                }
                app.show_preview(guess);
                app.refresh_if(&[Page::Overview, Page::Updates]);
                if app.settings.borrow().updates.exact {
                    app.look_closer();
                }
            },
        );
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
        let (Some(place), Some(installed)) =
            (self.data.borrow().place.clone(), self.slow.borrow().installed.clone())
        else {
            return;
        };
        let is_known = self.preview.borrow().as_ref().is_some_and(|preview| preview.exact.is_some());
        if is_known || updates.is_empty() || self.is_working() || self.busy.ahead.borrow().is_some() {
            return;
        }
        let cancel = Cancel::default();
        self.busy.ahead.replace(Some(cancel.clone()));
        self.refresh_if(&[Page::Updates]);
        let app = Rc::clone(self);
        let (wanted, stopped) = (updates.clone(), cancel.clone());
        let guess = self.preview.borrow().clone().unwrap_or_default();
        background(
            move || {
                let mut exact = preview::exact(&place, &installed, &updates, &Live::default(), &cancel)?;
                exact.add_what_is_here(&guess);
                anyhow::Ok(exact)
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
                app.refresh_if(&[Page::Overview, Page::Updates]);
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
        let app = Rc::clone(self);
        background(
            move || {
                let (store, usage) = Store::read(&list)?;
                let _ = place::remember(&place::cache("usage.json"), &usage);
                anyhow::Ok((Arc::new(store), usage))
            },
            move |result| {
                app.busy.weighing.set(false);
                match result {
                    Ok((store, usage)) => {
                        app.slow.borrow_mut().store = Some(store);
                        app.data.borrow_mut().usage = usage;
                    }
                    Err(error) => app.tell(format!("Cannot look into the store: {error}"), true),
                }
                app.refresh_if(&[Page::Overview, Page::Generations, Page::Storage]);
            },
        );
    }

    /// The store has changed, so what was known about it is old.
    fn weigh_again(self: &Rc<Self>) {
        self.slow.borrow_mut().store = None;
        self.weigh();
    }

    pub(super) fn refresh_if(self: &Rc<Self>, pages: &[Page]) {
        if pages.contains(&self.page.get()) {
            self.refresh();
        }
    }

    // Changing

    /// Builds a new system with these updates and switches. Nothing changes until it is switched on.
    pub(super) fn prepare(self: &Rc<Self>, updates: BTreeMap<String, String>, switches: Values) {
        let Some(place) = self.data.borrow().place.clone() else { return };
        // An older one that still waits is no longer wanted.
        let old = self.data.borrow().prepared.clone();
        let title = match (updates.len(), switches.len()) {
            (0, 0) => "Building your configuration".into(),
            (0, count) => format!("Applying {}", words::count(count, "change")),
            (count, _) => format!("Updating {}", words::count(count, "source")),
        };
        let (again_updates, again_switches) = (updates.clone(), switches.clone());
        self.again.replace(Some(Rc::new(move |app: &Rc<App>| {
            app.prepare(again_updates.clone(), again_switches.clone());
        })));
        let order = Order { place, updates, switches };
        self.start(
            &title,
            &prepare::STEPS,
            true,
            move |live, cancel| {
                if let Some(old) = old {
                    old.discard()?;
                }
                prepare::prepare(&order, live, cancel)
            },
            |app, prepared| {
                app.choices.borrow_mut().draft.clear();
                let text = if prepared.is_same { "Nothing changes" } else { "The new system is ready" };
                let mut data = app.data.borrow_mut();
                (data.prepared, data.is_current) = (Some(prepared), true);
                text.into()
            },
        );
    }

    /// Lets the system that was built take over.
    pub(super) fn activate(self: &Rc<Self>, prepared: Prepared, now: bool) {
        let again = prepared.clone();
        self.again.replace(Some(Rc::new(move |app: &Rc<App>| app.activate(again.clone(), now))));
        self.with_password(
            if now { "Switching to the new system" } else { "Preparing the next start" },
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
        self.again.replace(Some(Rc::new(move |app: &Rc<App>| app.go_to(number, now))));
        let action = if now { "switch" } else { "boot" };
        self.with_password(
            &format!("Going to generation {number}"),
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
        self.with_password(
            &format!("Removing {}", words::count(count, "generation")),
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
        title: &str,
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
            title,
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
        self.finished.replace(None);
        let app = Rc::clone(self);
        background(
            move || prepared.discard(),
            move |result| {
                match result {
                    Ok(()) => app.tell("Discarded. Your system stays as it is", false),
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
        self.finished.replace(None);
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
            "Cleaning up",
            &storage::CLEAN_STEPS,
            true,
            move |live, cancel| storage::collect(expected, live, cancel),
            |app, freed| {
                app.weigh_again();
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
            "Linking files that are the same",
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
            "Getting the new commits",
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
        self.start(
            &format!("Installing {attribute}"),
            &profiles::STEPS,
            false,
            move |live, cancel| profiles::add(&source, &wanted, allows_unfree, live, cancel),
            move |_, ()| format!("{name} is installed").into(),
        );
    }

    pub(super) fn remove_program(self: &Rc<Self>, name: &str) {
        let (gone, wanted) = (name.to_string(), name.to_string());
        self.start(
            &format!("Removing {name}"),
            &profiles::STEPS,
            false,
            move |live, cancel| profiles::remove(&wanted, live, cancel),
            move |_, ()| format!("{gone} is gone").into(),
        );
    }

    pub(super) fn update_programs(self: &Rc<Self>, names: Vec<String>) {
        let count = names.len();
        // They were allowed when they were installed, and Nix has forgotten that.
        let allows_unfree = {
            let index = self.slow.borrow().index.clone();
            let data = self.data.borrow();
            let is_unfree = |name: &String| {
                let entry = data.programs.iter().find(|one| one.name == *name);
                entry
                    .zip(index.as_ref())
                    .and_then(|(one, index)| index.get(one.short()))
                    .is_some_and(|one| !one.is_free)
            };
            names.iter().any(is_unfree)
        };
        self.start(
            &format!("Updating {}", words::count(count, "program")),
            &profiles::STEPS,
            false,
            move |live, cancel| profiles::upgrade(&names, allows_unfree, live, cancel),
            |_, ()| "Your programs are up to date".into(),
        );
    }

    pub(super) fn restore_programs(self: &Rc<Self>, number: u32) {
        self.start(
            &format!("Going back to version {number}"),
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
            "Changing the boot splash",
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
