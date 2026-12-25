//! Lets a page that writes itself anew stand among those that live. Each of them can be converted on its own, and this
//! goes away with the last one.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use gtk::{gdk, glib, prelude::*};

use super::{
    App,
    bar::Bar,
    page::{FADE, Living, Page, What},
    widgets::{clear, column, scrolled},
};
use crate::config::WindowMode;

/// How often a page that has to wait looks whether the mouse is up again.
const LET_GO: Duration = Duration::from_millis(40);

pub struct Filled {
    app: Weak<App>,
    page: Page,
    fill: fn(&Rc<App>, &gtk::Box),
    scroller: gtk::ScrolledWindow,
    content: gtk::Box,
    bar: RefCell<Bar>,
    is_shown: Rc<Cell<bool>>,
    /// The page is written anew as soon as the mouse is up.
    waits: Rc<Cell<bool>>,
}

impl App {
    /// What a page that is not converted yet wants to have in the bar. `fill` says it every time.
    pub(super) fn dock(&self, bar: Bar) {
        self.docked.replace(Some(bar));
    }
}

impl Filled {
    pub fn new(app: &Rc<App>, page: Page, fill: fn(&Rc<App>, &gtk::Box)) -> Self {
        let content = column(16.0);
        content.add_css_class("page");
        Self {
            app: Rc::downgrade(app),
            page,
            fill,
            scroller: scrolled(&content),
            content,
            bar: RefCell::default(),
            is_shown: Rc::default(),
            waits: Rc::default(),
        }
    }

    /// Whether a button of the mouse is down. A button that is replaced now would never notice the click.
    fn is_pressed(&self) -> bool {
        is_pressed(self.content.upcast_ref())
    }

    /// Writes the page again as soon as the button of the mouse is up.
    fn update_later(&self) {
        if self.waits.replace(true) {
            return;
        }
        let (app, page, waits) = (self.app.clone(), self.page, Rc::clone(&self.waits));
        let content = self.content.downgrade();
        let was_up = Cell::new(false);
        glib::timeout_add_local(LET_GO, move || {
            // The click itself comes a little after the button is up.
            let is_pressed = content.upgrade().is_some_and(|content| is_pressed(content.upcast_ref()));
            if is_pressed || !was_up.replace(true) {
                return glib::ControlFlow::Continue;
            }
            waits.set(false);
            if let Some(app) = app.upgrade() {
                app.changed_on(&[page], What::ALL);
            }
            glib::ControlFlow::Break
        });
    }

    /// Writes the page without moving it, and puts the keyboard back to where it was.
    fn write(&self) {
        let Some(app) = self.app.upgrade() else { return };
        app.docked.replace(None);
        let focus = focus_path(&self.content);
        let viewport = self.scroller.child().and_downcast::<gtk::Viewport>();
        // It would scroll to whatever gets the keyboard.
        let follows = |is_on: bool| viewport.iter().for_each(|viewport| viewport.set_scroll_to_focus(is_on));
        follows(false);
        (self.fill)(&app, &self.content);
        if let Some(focus) = focus {
            follow(&self.content, &focus);
        }
        follows(true);
        self.bar.replace(app.docked.take().unwrap_or_default());
        if app.form() == WindowMode::Panel {
            hide_name(self.content.upcast_ref(), self.page);
        }
    }
}

impl Living for Filled {
    fn widget(&self) -> gtk::Widget {
        self.scroller.clone().upcast()
    }

    fn update(&self, _: What) {
        if self.content.first_child().is_some() && self.is_pressed() {
            self.update_later();
        } else {
            self.write();
        }
    }

    fn bar(&self) -> Bar {
        // A page may also change its bar without being written anew.
        if let Some(bar) = self.app.upgrade().and_then(|app| app.docked.take()) {
            self.bar.replace(bar);
        }
        self.bar.borrow().clone()
    }

    /// A page that is away does not change with the data, so it must not keep anything that moves. It stays until the
    /// next page has covered it.
    fn shown(&self, is_shown: bool) {
        self.is_shown.set(is_shown);
        if is_shown {
            if self.content.first_child().is_none() {
                self.write();
            }
            return;
        }
        let (content, is_shown) = (self.content.downgrade(), Rc::clone(&self.is_shown));
        glib::timeout_add_local_once(Duration::from_millis(u64::from(2 * FADE)), move || {
            if let Some(content) = content.upgrade().filter(|_| !is_shown.get()) {
                clear(&content);
            }
        });
    }
}

fn is_pressed(widget: &gtk::Widget) -> bool {
    let Some(surface) = widget.native().and_then(|native| native.surface()) else { return false };
    let pointer = surface.display().default_seat().and_then(|seat| seat.pointer());
    let state = pointer.and_then(|pointer| surface.device_position(&pointer)).map(|(_, _, state)| state);
    state.is_some_and(|state| state.contains(gdk::ModifierType::BUTTON1_MASK))
}

/// Takes away the title of a page if it says no more than the name of the page, which is right above it in the side
/// panel.
fn hide_name(content: &gtk::Widget, page: Page) {
    let first = std::iter::successors(content.first_child(), WidgetExt::first_child).take(4);
    for title in first.filter_map(|widget| widget.downcast::<gtk::Label>().ok()) {
        title.set_visible(!title.has_css_class("title") || title.label() != page.name());
    }
}

/// Which child of which child has the focus, starting from the page.
fn focus_path(content: &gtk::Box) -> Option<Vec<usize>> {
    let mut widget = content.root()?.focus().filter(|focus| focus.is_ancestor(content))?;
    let mut path = Vec::new();
    while widget != *content {
        path.push(std::iter::successors(widget.prev_sibling(), WidgetExt::prev_sibling).count());
        widget = widget.parent()?;
    }
    path.reverse();
    Some(path)
}

/// Focuses the widget in the same place, or what is close to it if there is less now.
fn follow(content: &gtk::Box, path: &[usize]) {
    let mut widget: gtk::Widget = content.clone().upcast();
    for number in path {
        let Some(first) = widget.first_child() else { break };
        widget = std::iter::successors(Some(first), WidgetExt::next_sibling)
            .take(number + 1)
            .last()
            .unwrap_or(widget);
    }
    while !widget.grab_focus() && widget != *content {
        let Some(parent) = widget.parent() else { return };
        widget = parent;
    }
}
