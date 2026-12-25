//! What every job has in common, from its start until everybody knows how it ended.

mod finding;
mod orders;
mod records;

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use anyhow::Result;
use gtk::{gio, glib, prelude::*};

use super::{
    App, look,
    messages::Notice,
    page::{Page, What},
    words,
};
use crate::{
    engine::{
        changed::Changed,
        check::now,
        dots,
        explain::{Problem, guarded},
        history::{self, End, History, Subject, Task},
        live::Live,
        past::Past,
        prepare,
        recorder::{Ending, Recorder, Ticket},
    },
    util::{Cancel, Cancelled},
};

type Steps = [(&'static str, &'static str)];

/// How often the picture of a job is brought up to date.
const BEAT: Duration = Duration::from_millis(80);
/// How long the end of a job can be seen before the program goes on.
const REST: Duration = Duration::from_millis(1400);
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

/// Looks up in the history how long all of this took the last times. The job does not wait for that.
fn remember(live: &Live, task: &Task) {
    let (live, task) = (live.clone(), task.clone());
    std::thread::spawn(move || live.remember(Past::read(&History::open(), &task)));
}

impl Job {
    /// Whether the page that it was started from shows how it goes and what came of it.
    pub fn is_in_place(&self) -> bool {
        matches!(self.task, Task::Dots(_) | Task::SignIn)
    }
}

impl App {
    pub(super) fn is_working(&self) -> bool {
        self.job.borrow().is_some()
    }

    /// Runs something slow on another thread. It goes on without a window. A large job has a page of its own, a small
    /// one only its place in the sidebar. `then` puts the result in place and says in a few words what it is.
    pub(super) fn start<T: Send + 'static>(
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
        let recorder =
            Recorder::start(History::open(), self.settings.borrow().jobs.keep, subject.clone(), &live);
        remember(&live, &subject.task);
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
        self.changed(What::JOB);
        if is_large {
            self.go(Page::Activity);
        }
        let app = Rc::downgrade(self);
        glib::timeout_add_local(BEAT, move || {
            let Some(app) = app.upgrade().filter(|app| app.is_working()) else {
                return glib::ControlFlow::Break;
            };
            app.changed_on(&[Page::Activity], What::BEAT);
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
            // What comes next shows it for longer than a moment.
            if self.waits(job) {
                return;
            }
            job.end.replace(Some(text.into()));
        }
        self.changed_on(&[Page::Activity], What::BEAT);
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

    /// Whether the page of the job has more to say when it is over: a new system waits there for an answer, and a switch
    /// has changed something that people should know.
    fn waits(&self, job: &Job) -> bool {
        let is_new = job.live.lock().steps.iter().any(|step| step.name == prepare::COMPARE);
        self.landing.borrow().is_some() || is_new && self.data.borrow().prepared.is_some()
    }

    fn finish(self: &Rc<Self>, job: Job, ending: Ending, written: async_channel::Receiver<()>) {
        let has_step = |name: &str| job.live.lock().steps.iter().any(|step| step.name == name);
        let is_on_page = self.page.get() == Page::Activity;
        let is_on_its_own = job.is_in_place() && self.page.get() == job.from && self.is_visible();
        let says_itself = is_on_its_own && matches!(job.task, Task::Dots(dots::Order::Sync(_)));
        let has_worked = ending.end == End::Worked;
        let waits = has_worked && self.waits(&job);
        let is_switch = has_step(prepare::SWITCH) && !job.is_in_place();
        let to = if has_worked && is_switch { Page::Overview } else { job.from };
        let notice = Notice { text: ending.text, bad: ending.is_bad };
        let tells = self.settings.borrow().jobs.notify && !self.is_focused();
        let message = (tells && !notice.text.is_empty()).then(|| message(&notice, &job.title));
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
        let has_failed = self.finished.borrow().is_some();
        // A failure has a page of its own, and its place says so until somebody has seen it.
        if !stays && !has_failed && !says_itself {
            self.tell(notice.text, notice.bad);
        }
        glib::spawn_future_local(Rc::clone(self).let_go(job.hold, record, written, message));
        if !is_on_page {
            self.landing.take();
        }
        if self.quitting.get() {
            return;
        }
        if is_on_page && !stays {
            self.go(to)
        } else if is_on_its_own && has_failed {
            // Somebody waits for it there, and the reason needs more room.
            self.go(Page::Activity)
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
