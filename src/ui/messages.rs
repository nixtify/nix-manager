//! What the program has to say in passing. Messages lie above the page and push nothing. Good news goes on its own, bad
//! news stays until somebody closes it.

use std::{cell::Cell, rc::Rc, time::Duration};

use gtk::{Align, glib, prelude::*};

use super::{
    App, look,
    motion::{self, Spring},
    style,
    widgets::{column, icon, icon_button, line, paragraph, px, set_class},
};

/// How long a message stays, and how much longer for every letter.
const STAYS: (Duration, Duration) = (Duration::from_millis(2600), Duration::from_millis(35));
/// How long somebody has to be gone from a message that he pointed at.
const AGAIN: Duration = Duration::from_millis(600);

/// Something to say. It exists until its message is gone, also without a window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub bad: bool,
}

impl<T: Into<String>> From<T> for Notice {
    fn from(text: T) -> Self {
        Self { text: text.into(), bad: false }
    }
}

/// Where the messages are, the newest at the bottom.
pub struct Messages {
    pub place: gtk::Box,
}

impl Messages {
    pub fn new() -> Self {
        let place = column(0.0);
        place.set_halign(Align::Center);
        place.set_valign(Align::End);
        Self { place }
    }
}

impl App {
    /// Says something in passing.
    pub(super) fn tell(self: &Rc<Self>, text: impl Into<String>, bad: bool) {
        let notice = Rc::new(Notice { text: text.into(), bad });
        if notice.text.is_empty() {
            return;
        }
        // One piece of good news at a time, and nothing twice.
        self.forget(|other| !other.bad || *other == *notice);
        self.notices.borrow_mut().push(Rc::clone(&notice));
        self.show_message(&notice);
    }

    /// Takes back what was said, except for bad news.
    pub(super) fn hush(&self) {
        self.forget(|notice| !notice.bad);
    }

    /// Takes all messages away, because something new begins.
    pub(super) fn hush_all(&self) {
        self.forget(|_| true);
    }

    /// Says everything again that was said without a window, or in one that is gone.
    pub(super) fn show_messages(self: &Rc<Self>) {
        for notice in self.notices.borrow().clone() {
            self.show_message(&notice);
        }
    }

    pub(super) fn forget(&self, is_old: impl Fn(&Notice) -> bool) {
        self.notices.borrow_mut().retain(|notice| !is_old(notice));
        if let Some(view) = &*self.view.borrow() {
            let mut next = view.messages.place.first_child();
            while let Some(message) = next {
                next = message.next_sibling();
                let is_there =
                    self.notices.borrow().iter().any(|notice| message.widget_name() == name(notice));
                if !is_there {
                    leave(&message);
                }
            }
        }
    }

    fn show_message(self: &Rc<Self>, notice: &Rc<Notice>) {
        let view = self.view.borrow();
        let Some(view) = &*view else { return };
        let message = line(12.0);
        message.add_css_class("message");
        set_class(&message, "wrong", notice.bad);
        message.set_widget_name(&name(notice));
        message.set_halign(Align::Center);
        let sign = icon(if notice.bad { "alert" } else { "check" });
        let text = paragraph(&notice.text, &[]);
        text.set_natural_wrap_mode(gtk::NaturalWrapMode::Word);
        text.set_max_width_chars(style::READABLE);
        message.append(&sign);
        message.append(&text);
        let gone = {
            let (app, notice) = (Rc::downgrade(self), Rc::downgrade(notice));
            move || {
                if let (Some(app), Some(notice)) = (app.upgrade(), notice.upgrade()) {
                    app.forget(|other| std::ptr::eq(other, &*notice));
                }
            }
        };
        if notice.bad {
            message.append(&icon_button("close", "Close this message", gone));
        } else {
            let long = STAYS.0 + STAYS.1 * notice.text.chars().count() as u32;
            wait(&message, long, gone);
        }
        let urgency = if notice.bad {
            gtk::AccessibleAnnouncementPriority::High
        } else {
            gtk::AccessibleAnnouncementPriority::Medium
        };
        view.messages.place.append(&message);
        view.messages.place.announce(&notice.text, urgency);
        come(&message);
    }
}

/// Messages are found again by what they say.
fn name(notice: &Notice) -> String {
    format!("message: {}", notice.text)
}

/// Does something after a while, but not while somebody points at the message.
fn wait(message: &gtk::Box, long: Duration, then: impl Fn() + 'static) {
    let pointer = gtk::EventControllerMotion::new();
    message.add_controller(pointer.clone());
    let message = message.downgrade();
    glib::timeout_add_local_once(long, move || {
        glib::timeout_add_local(AGAIN, move || {
            if message.upgrade().is_some() && pointer.contains_pointer() {
                return glib::ControlFlow::Continue;
            }
            then();
            glib::ControlFlow::Break
        });
    });
}

/// It comes up from the edge below it, and keeps this distance from then on.
fn come(message: &gtk::Box) {
    let far = px(style::ABOVE);
    message.set_margin_bottom(far);
    if !look().animations {
        return;
    }
    let spring = Spring::default();
    message.set_opacity(0.0);
    motion::run(message, move |message, seconds| {
        let moves = spring.step(1.0, seconds, 320.0, 0.2);
        motion::light_up(message, spring.at());
        message.set_margin_bottom((f64::from(far) * spring.at()).round() as i32);
        moves
    });
}

fn leave(message: &gtk::Widget) {
    let gone = |message: &gtk::Widget| {
        if let Some(place) = message.parent().and_downcast::<gtk::Box>() {
            place.remove(message);
        }
    };
    // It cannot be found again, and nothing below it waits for a click that was meant for something else.
    message.set_widget_name("message");
    message.set_can_target(false);
    if !look().animations || !message.is_mapped() {
        gone(message);
        return;
    }
    let left = Cell::new(1.0);
    motion::run(message, move |message, seconds| {
        left.set(left.get() - seconds / 0.12);
        message.set_opacity(f64::max(left.get(), 0.0));
        if left.get() <= 0.0 {
            let message = message.clone();
            // Not in the middle of drawing it.
            glib::idle_add_local_once(move || gone(&message));
        }
        left.get() > 0.0
    });
}
