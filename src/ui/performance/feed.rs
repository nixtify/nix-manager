//! Asks the computer how it is, for as long as somebody looks at the page. It belongs to the program and not to the
//! window, so what was seen before is still there when somebody comes back.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gtk::glib;

use super::{
    ending::Endings,
    record::{EVERY, Record},
};
use crate::engine::performance::{Moment, Monitor};

/// The first look says what is there, and the second one how busy it is. So that one comes soon.
const FIRST: Duration = Duration::from_millis(500);

#[derive(Default)]
pub struct Feed {
    pub record: RefCell<Record>,
    /// Made where it is used, because it takes a while to find all sensors. It stays when nobody looks.
    monitor: Arc<Mutex<Option<Monitor>>>,
    is_wanted: Arc<AtomicBool>,
    /// Whether the next look has to leave out nothing.
    is_thorough: Arc<AtomicBool>,
    is_running: Cell<bool>,
    /// What the page will show when it goes on, while its numbers stand still.
    ahead: RefCell<Option<Record>>,
    tell: RefCell<Option<Rc<dyn Fn()>>>,
    /// A program that is on its way out does not stop with the page.
    pub endings: Rc<Endings>,
}

impl Feed {
    /// Runs `tell` whenever there is something new to show, until `rest`.
    pub fn watch(self: &Rc<Self>, tell: impl Fn() + 'static) {
        self.tell.replace(Some(Rc::new(tell)));
        self.is_wanted.store(true, Ordering::Relaxed);
        if !self.is_running.replace(true) {
            self.run();
        }
    }

    /// Nobody looks any more. The thread ends after the look that it is at.
    pub fn rest(&self) {
        self.is_wanted.store(false, Ordering::Relaxed);
        self.tell.take();
    }

    /// Something was done to a process, so the next look has to see it.
    pub fn look_again(&self) {
        self.is_thorough.store(true, Ordering::Relaxed);
    }

    fn run(self: &Rc<Self>) {
        let (sender, receiver) = async_channel::bounded(1);
        let (monitor, is_wanted) = (Arc::clone(&self.monitor), Arc::clone(&self.is_wanted));
        let is_thorough = Arc::clone(&self.is_thorough);
        std::thread::spawn(move || {
            let mut monitor = monitor.lock().unwrap_or_else(PoisonError::into_inner);
            let monitor = monitor.get_or_insert_with(Monitor::default);
            let mut times = [FIRST; 2].into_iter().chain(std::iter::repeat(EVERY));
            while is_wanted.load(Ordering::Relaxed)
                && let Some(time) = times.next()
            {
                if is_thorough.swap(false, Ordering::Relaxed) {
                    monitor.look_again();
                }
                if sender.send_blocking(monitor.look(time)).is_err() {
                    break;
                }
            }
            monitor.pause();
        });
        let feed = Rc::clone(self);
        glib::spawn_future_local(async move {
            while let Ok(moment) = receiver.recv().await {
                feed.take(moment);
            }
            // Somebody can have come back just when the thread was about to end.
            if feed.is_wanted.load(Ordering::Relaxed) {
                feed.run();
            } else {
                feed.is_running.set(false);
            }
        });
    }

    fn take(&self, moment: Moment) {
        let now = Instant::now();
        if let Some(ahead) = &mut *self.ahead.borrow_mut() {
            ahead.add(moment, now);
            return;
        }
        self.record.borrow_mut().add(moment, now);
        let tell = self.tell.borrow().clone();
        if let Some(tell) = tell {
            tell();
        }
    }

    pub fn is_held(&self) -> bool {
        self.ahead.borrow().is_some()
    }

    /// Lets the numbers on the page stand still, or go on with everything that has happened since.
    pub fn hold(&self, is_held: bool) {
        if is_held {
            self.ahead.replace(Some(self.record.borrow().clone()));
        } else if let Some(ahead) = self.ahead.take() {
            self.record.replace(ahead);
        }
    }
}
