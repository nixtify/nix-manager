//! Jobs that are over: how they ended, who knows about that, and the report about one of them.

use std::rc::Rc;

use anyhow::Result;
use gtk::prelude::*;

use super::{
    super::{
        App,
        page::Page,
        widgets::{background, copy_text},
    },
    Finished, MESSAGE,
};
use crate::engine::{
    self,
    explain::{ASK_FOR_HELP, Problem},
    history::{History, Record},
    live::Live,
    prepare::Prepared,
    recorder::Ticket,
    redact::{self, Person},
    report,
};

impl App {
    /// Shows how the last jobs ended, if there was no window at that time or somebody has not closed the failure yet.
    pub(in crate::ui) fn look_back(self: &Rc<Self>) {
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
    pub(in crate::ui) fn show_job(self: &Rc<Self>, number: u32) {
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
    pub(in crate::ui) fn is_seen_now(&self) {
        self.gtk.withdraw_notification(MESSAGE);
        // A failure stays until somebody closes it.
        if let Some(unseen) = self.unseen.take()
            && self.finished.borrow().is_none()
        {
            self.see(unseen.record);
        }
    }

    /// Closes a job that did not work for good. The answer is the page that it was started from.
    pub(in crate::ui) fn put_away(&self) -> Option<Page> {
        self.landing.take();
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

    /// What a report has in it, and what not.
    pub(in crate::ui) fn about_report(&self) -> &'static str {
        if self.settings.borrow().jobs.nameless {
            "Everything about this job. Names, addresses and passwords are left out if they are recognized, so read it first"
        } else {
            "Everything about this job, with names and addresses. Passwords are left out if they are recognized, so read it first"
        }
    }

    /// Copies everything about the job that did not work, for somebody who helps.
    pub(in crate::ui) fn copy_report(self: &Rc<Self>) {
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
        let is_nameless = self.settings.borrow().jobs.nameless;
        background(
            move || {
                let (history, person) = (History::open(), is_nameless.then(Person::here));
                Ok(match record.number().and_then(|number| history.read(number)) {
                    Some(record) => report::write(&history, &record, person.as_ref()),
                    None => redact::for_others(&short, person.as_ref()),
                })
            },
            move |text: Result<String>| match text {
                Ok(text) => {
                    copy_text(&text);
                    app.answer("Copied");
                }
                Err(error) => app.tell(format!("The report cannot be written: {error}"), true),
            },
        );
    }
}
