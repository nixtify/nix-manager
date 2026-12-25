//! The window in its three forms: floating above everything, an ordinary one, or a panel at the side of the screen.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gtk::{Align, gdk, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use super::{
    App, Notice, Page, SIZE, look,
    motion::{Spring, run},
    style::BODY,
    widgets::{
        clear, column, describe, icon, icon_button, label, line, paragraph, px, pxf, scrolled, set_narrow,
        text_button,
    },
};
use crate::{
    NAME, TITLE,
    config::{Side, Size, WindowMode},
    theme::Theme,
};

/// A window that is wider than this for its height has long lines and empty corners.
const WIDEST: f32 = 16.0 / 10.0;
/// How often a page that has to wait looks whether the mouse is up again.
const LET_GO: Duration = Duration::from_millis(40);
/// What stays visible around the panel on small monitors.
const EDGE: i32 = 16;
/// Width of the side panel at 100%, and how far it stays away from the edges of the screen.
const PANEL: (f32, f32) = (460.0, 10.0);
/// Above this width at 100%, lists have room for one more column. The usual window on a monitor with 1920 by 1080
/// pixels is just above it.
const WIDE: f32 = 1000.0;
/// Below this width at 100%, the sidebar shows symbols only.
const COMPACT: f32 = 760.0;
/// Below this width at 100%, a page puts controls below their description.
const NARROW: f32 = 560.0;
/// The window can be made this small at 100%, so that it fits into half or a third of a monitor.
const LEAST: (f32, f32) = (420.0, 320.0);

struct Sheet {
    layer: gtk::Overlay,
    /// What had the focus before, so that the keyboard goes on from there afterwards.
    before: Option<gtk::Widget>,
}

/// The line at the bottom.
struct Status {
    frame: gtk::Box,
    text: gtk::Label,
    progress: gtk::ProgressBar,
    show: gtk::Button,
    stop: gtk::Button,
    dismiss: gtk::Button,
}

pub struct View {
    pub window: gtk::ApplicationWindow,
    /// What this window is. The setting may already say something else.
    form: WindowMode,
    side: Side,
    slide: Rc<Slide>,
    overlay: gtk::Overlay,
    panel: gtk::ScrolledWindow,
    navigation: gtk::Box,
    stack: gtk::Stack,
    pages: Vec<(Page, gtk::Box)>,
    buttons: Vec<(Page, gtk::ToggleButton)>,
    status: Status,
    /// What can be done with the visible page. It stays in place while the page scrolls.
    dock: gtk::Box,
    /// Sheets that are open, the topmost last.
    sheets: RefCell<Vec<Sheet>>,
}

/// How far the side panel has come in, from 0 to 1.
#[derive(Default)]
struct Slide {
    spring: Spring,
    is_leaving: Cell<bool>,
}

impl Slide {
    /// Where the panel is on a screen of this size.
    fn place(&self, side: Side, (width, height): (i32, i32)) -> gdk::Rectangle {
        let gap = px(PANEL.1);
        let wide = panel_width(width);
        let away = (f64::from(wide + gap) * (1.0 - self.spring.at())).round() as i32;
        let x = match side {
            Side::Left => gap - away,
            Side::Right => width - gap - wide + away,
        };
        gdk::Rectangle::new(x, gap, wide, (height - 2 * gap).max(1))
    }
}

fn panel_width(screen: i32) -> i32 {
    px(PANEL.0).min(screen - 2 * px(PANEL.1)).max(1)
}

impl View {
    /// Lets the side panel come in from its edge.
    fn slide_in(&self) {
        let slide = Rc::clone(&self.slide);
        slide.spring.jump(0.0);
        run(&self.overlay, move |overlay, seconds| {
            let moves = !slide.is_leaving.get() && slide.spring.step(1.0, seconds, 260.0, 0.22);
            overlay.queue_allocate();
            moves
        });
    }

    /// Takes the window away. The side panel goes back to where it came from, and is already out of reach on its way.
    fn leave(self) {
        if self.form != WindowMode::Panel || !look().animations || !self.window.is_visible() {
            self.window.destroy();
            return;
        }
        self.window.set_keyboard_mode(KeyboardMode::None);
        if let Some(surface) = self.window.surface() {
            surface.set_input_region(Some(&gtk::cairo::Region::create()));
        }
        self.slide.is_leaving.set(true);
        let (slide, window) = (self.slide, self.window);
        run(&self.overlay, move |overlay, seconds| {
            slide.spring.step(0.0, seconds, 420.0, 0.0);
            overlay.queue_allocate();
            let is_gone = slide.spring.at() < 0.01;
            if is_gone {
                let window = window.clone();
                // Not in the middle of drawing it.
                glib::idle_add_local_once(move || window.destroy());
            }
            !is_gone
        });
    }
}

/// Interface size for a monitor. Large ones get slightly larger text, because they are usually farther away. Most of
/// their room goes into the window and not into the text.
fn automatic_scale(monitor_height: i32) -> f32 {
    (monitor_height as f32 / 1080.0).powf(0.35).clamp(0.9, 1.6)
}

/// The closest scale at which text has whole pixels. In between, letters, lines and spaces would all be rounded
/// differently and no longer fit together.
fn whole_text(scale: f32) -> f32 {
    (scale * BODY).round() / BODY
}

fn wanted_scale(percent: u32, theme: &Theme, monitor_height: i32) -> f32 {
    let base = if percent == 0 { automatic_scale(monitor_height) } else { percent as f32 / 100.0 };
    whole_text((base * theme.scale).clamp(0.6, 3.0))
}

/// A part of the monitor, but never too small to work with and never over the edge.
fn window_size(size: Size, (width, height): (i32, i32)) -> (i32, i32) {
    let share = match size {
        Size::Small => 0.6,
        Size::Medium => 0.72,
        Size::Large => 0.86,
    };
    let fit = |wanted: f32, room: i32| (wanted.round() as i32).min(room - 2 * EDGE).max(1);
    let tall = (height as f32 * share).max(pxf(SIZE.1));
    let wide = (width as f32 * share).min(tall * WIDEST).max(pxf(SIZE.0));
    (fit(wide, width), fit(tall, height))
}

impl App {
    /// Does what the command line asked for. The side panel closes when it is asked for again, unless another page is
    /// wanted.
    pub(super) fn open(self: &Rc<Self>, as_panel: bool, page: Option<Page>) {
        let before = self.view.borrow().as_ref().map(|view| (view.form, view.window.is_visible()));
        let was_panel = self.wanted.get() == Some(WindowMode::Panel) || self.form() == WindowMode::Panel;
        let is_seen = page.is_none_or(|page| page == self.page.get());
        if as_panel && was_panel && is_seen && before.is_some_and(|(_, is_visible)| is_visible) {
            self.close();
            return;
        }
        self.wanted.set(as_panel.then_some(WindowMode::Panel));
        if before.is_some_and(|(form, _)| form != self.form())
            && let Some(view) = self.view.take()
        {
            // Keeps the program alive until the other one is there.
            let _hold = self.gtk.hold();
            view.leave();
            self.show();
        }
        self.show();
        self.go(page.unwrap_or(self.page.get()));
    }

    pub(super) fn show(self: &Rc<Self>) {
        if self.view.borrow().is_none() {
            self.build();
        }
        if let Some(view) = &*self.view.borrow() {
            view.window.set_visible(true);
            view.window.present();
        }
        self.is_seen_now();
    }

    /// Creates the window again, for everything that cannot change while it is open.
    pub(super) fn rebuild(self: &Rc<Self>) {
        if self.view.borrow().is_none() {
            return;
        }
        let app = Rc::clone(self);
        // Later, because the widget that asked for this is still handling its click.
        glib::idle_add_local_once(move || {
            let hold = app.gtk.hold();
            let position = app.position().map(|position| position.value());
            let before = app.view.take().map(|view| {
                view.window.destroy();
                (view.form, view.side, view.slide.spring.at())
            });
            app.show();
            // It comes in from where it was, and only starts at the edge if it was not there before.
            if let Some(view) = &*app.view.borrow()
                && let Some((form, side, at)) = before
                && (form, side) == (view.form, view.side)
            {
                view.slide.spring.jump(at);
            }
            let shown = Rc::clone(&app);
            glib::timeout_add_local_once(Duration::from_millis(100), move || {
                if let (Some(value), Some(position)) = (position, shown.position()) {
                    position.set_value(value);
                }
            });
            drop(hold);
        });
    }

    /// How far the visible page is scrolled.
    fn position(&self) -> Option<gtk::Adjustment> {
        let view = self.view.borrow();
        let page = view.as_ref()?.stack.visible_child()?;
        page.downcast_ref::<gtk::ScrolledWindow>().map(gtk::ScrolledWindow::vadjustment)
    }

    /// What a window is that opens now. Without layers on this desktop it can only be an ordinary one.
    pub(super) fn form(&self) -> WindowMode {
        if gtk4_layer_shell::is_supported() {
            self.wanted.get().unwrap_or(self.settings.borrow().ui.window)
        } else {
            WindowMode::Window
        }
    }

    /// Whether the window stands above those of other programs.
    fn floats(&self) -> bool {
        self.view.borrow().as_ref().map_or_else(|| self.form(), |view| view.form) != WindowMode::Window
    }

    fn build(self: &Rc<Self>) {
        let form = self.form();
        let side = self.settings.borrow().ui.side;
        // The desktop only says where a window is once it is there. Without the last answer, a window on any other than
        // the first monitor would be made for the wrong size again and again.
        let (monitor_width, monitor_height) =
            self.screen.get().or_else(first_monitor).unwrap_or((1920, 1080));
        let percent = self.settings.borrow().ui.scale;
        self.set_scale(wanted_scale(percent, &self.theme.borrow(), monitor_height));
        let size = self.settings.borrow().ui.size;
        let (width, height) = window_size(size, (monitor_width, monitor_height));

        let window = gtk::ApplicationWindow::builder()
            .application(&self.gtk)
            .title(TITLE)
            .css_classes([
                "tool",
                match form {
                    WindowMode::Overlay => "overlay",
                    WindowMode::Window => "plain",
                    WindowMode::Panel => "slim",
                },
            ])
            .build();
        let (navigation, buttons) =
            if form == WindowMode::Panel { self.strip() } else { self.navigation(form) };
        // The pages are written right away, and should fit without being written twice.
        let inner = if form == WindowMode::Panel { panel_width(monitor_width) } else { width } as f32;
        let (_, narrow, wide) = room(form, inner);
        super::NARROW.set(narrow);
        super::WIDE.set(wide);

        let stack = gtk::Stack::builder().hexpand(true).vexpand(true).vhomogeneous(false).build();
        if self.theme.borrow().animations {
            stack.set_transition_type(gtk::StackTransitionType::Crossfade);
            stack.set_transition_duration(120);
        }
        let mut pages = Vec::new();
        for page in Page::ALL {
            let content = column(16.0);
            content.add_css_class("page");
            stack.add_named(&scrolled(&content), Some(page.name()));
            pages.push((page, content));
        }
        let status = self.status();
        let body = column(0.0);
        let dock = column(12.0);
        dock.add_css_class("dock");
        body.append(&stack);
        body.append(&dock);
        body.append(&status.frame);

        let frame = if form == WindowMode::Panel { column(0.0) } else { line(0.0) };
        frame.append(&navigation);
        frame.append(&body);
        // GTK takes the smallest window size from the widgets as they are now, and would never let the window
        // become small enough for them to adapt. A scroller in between hides that size. It never scrolls.
        let panel = gtk::ScrolledWindow::builder()
            .css_classes(["panel"])
            .overflow(gtk::Overflow::Hidden)
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::External)
            .child(&frame)
            .build();

        let overlay = gtk::Overlay::new();
        let slide = Rc::new(Slide::default());
        slide.spring.jump(1.0);
        if form != WindowMode::Window {
            window.init_layer_shell();
            let is_panel = form == WindowMode::Panel;
            // A name of its own, because a desktop that blurs what is behind the other one would blur the whole screen.
            window.set_namespace(Some(&if is_panel { format!("{NAME}-panel") } else { NAME.to_string() }));
            window.set_layer(Layer::Overlay);
            window.set_keyboard_mode(KeyboardMode::Exclusive);
            // The side panel leaves the bar of the desktop alone. The button that opened it is there, too.
            window.set_exclusive_zone(if is_panel { 0 } else { -1 });
            for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
                window.set_anchor(edge, true);
            }
            // It covers the whole screen, also where nothing is to be seen, so that a click outside closes the window.
            let scrim = gtk::Box::builder().hexpand(true).vexpand(true).build();
            if !is_panel {
                scrim.add_css_class("scrim");
            }
            let click = gtk::GestureClick::new();
            click.connect_released(glib::clone!(
                #[strong(rename_to = app)]
                self,
                move |_, _, _, _| app.close()
            ));
            scrim.add_controller(click);
            overlay.set_child(Some(&scrim));
            if is_panel {
                // Sheets have to lie on the panel as well.
                overlay.connect_get_child_position(glib::clone!(
                    #[strong]
                    slide,
                    move |overlay, _| Some(slide.place(side, (overlay.width(), overlay.height())))
                ));
            } else {
                panel.set_halign(Align::Center);
                panel.set_valign(Align::Center);
                panel.set_size_request(width, height);
            }
            overlay.add_overlay(&panel);
        } else {
            panel.set_size_request(px(LEAST.0), px(LEAST.1));
            window.set_default_size(width, height);
            // Keeps rounded corners and resize borders without a bar at the top.
            window.set_titlebar(Some(&gtk::Box::builder().visible(false).build()));
            overlay.set_child(Some(&panel));
        }
        if form != WindowMode::Window {
            // Nobody should see a window that is made again for another monitor. `fit` shows it.
            overlay.set_opacity(0.0);
        }
        window.set_child(Some(&overlay));

        window.connect_close_request(glib::clone!(
            #[strong(rename_to = app)]
            self,
            move |_| {
                app.view.replace(None);
                app.wanted.set(None);
                glib::Propagation::Proceed
            }
        ));
        window.add_controller(self.shortcuts());
        window.connect_realize(glib::clone!(
            #[strong(rename_to = app)]
            self,
            move |window| {
                let Some(surface) = window.surface() else { return };
                let app = Rc::clone(&app);
                // Sizes must not change in the middle of a layout.
                let fit = move || {
                    let app = Rc::clone(&app);
                    glib::idle_add_local_once(move || app.fit());
                };
                surface.connect_enter_monitor(glib::clone!(
                    #[strong]
                    fit,
                    move |_, _| fit()
                ));
                surface.connect_layout(move |_, _, _| fit());
            }
        ));

        let view = View {
            window,
            form,
            side,
            slide,
            overlay,
            panel,
            navigation,
            stack,
            pages,
            buttons,
            status,
            dock,
            sheets: RefCell::default(),
        };
        if form == WindowMode::Panel && look().animations {
            view.slide_in();
        }
        #[cfg(debug_assertions)]
        super::film::start(view.panel.upcast_ref());
        self.view.replace(Some(view));
        self.go(self.page.get());
    }

    /// Adapts to the real size of the window, which for the overlay is the whole monitor.
    fn fit(self: &Rc<Self>) {
        let view = self.view.borrow();
        let Some(view) = &*view else { return };
        // Not the size of the surface, because that includes the invisible border around the window.
        let (width, height) = (view.window.width(), view.window.height());
        if width == 0 || height == 0 {
            return;
        }
        // The side panel is lower than the monitor where a bar takes some of it.
        let screen = match view.form {
            WindowMode::Overlay => Some((width, height)),
            _ => monitor_of(&view.window),
        };
        if let Some(screen) = screen {
            self.screen.set(Some(screen));
            let wanted = wanted_scale(self.settings.borrow().ui.scale, &self.theme.borrow(), screen.1);
            if (wanted - super::scale()).abs() > 0.02 {
                // Another monitor than expected. Spacing and icons are fixed when widgets are made.
                self.set_scale(wanted);
                self.rebuild();
                return;
            }
        }
        view.overlay.set_opacity(1.0);
        let inner = match view.form {
            WindowMode::Overlay => {
                let (width, height) = window_size(self.settings.borrow().ui.size, (width, height));
                if (view.panel.width_request(), view.panel.height_request()) != (width, height) {
                    view.panel.set_size_request(width, height);
                }
                width
            }
            WindowMode::Window => width,
            WindowMode::Panel => panel_width(width),
        };
        let (compact, narrow, wide) = room(view.form, inner as f32);
        if view.form != WindowMode::Panel {
            set_compact(&view.navigation, compact);
        }
        let is_other = super::NARROW.replace(narrow) != narrow;
        if is_other {
            set_narrow(view.stack.upcast_ref(), narrow);
        }
        if super::WIDE.replace(wide) != wide || is_other {
            // Later, because this runs while the window is being laid out.
            let app = Rc::clone(self);
            glib::idle_add_local_once(move || app.refresh());
        }
    }

    /// The button of a page, without its content.
    fn page_button(self: &Rc<Self>, page: Page, content: &gtk::Box) -> gtk::ToggleButton {
        let button = gtk::ToggleButton::builder().child(content).css_classes(["nav"]).build();
        describe(&button, page.name());
        let app = Rc::clone(self);
        button.connect_clicked(move |_| app.go(page));
        if page == Page::Activity {
            button.add_css_class("activity");
        }
        button
    }

    /// The pages of the side panel: a row of symbols, and the name of the page that is open.
    fn strip(self: &Rc<Self>) -> (gtk::Box, Vec<(Page, gtk::ToggleButton)>) {
        let frame = line(4.0);
        frame.add_css_class("strip");
        let mut buttons: Vec<(Page, gtk::ToggleButton)> = Vec::new();
        for page in Page::ALL {
            if page == Page::Activity {
                frame.append(&gtk::Box::builder().hexpand(true).build());
            }
            let content = line(0.0);
            content.append(&icon(page.symbol()));
            let name = label(page.name(), &[]);
            name.set_ellipsize(gtk::pango::EllipsizeMode::None);
            name.set_margin_start(px(8.0));
            let name = gtk::Revealer::builder()
                .child(&name)
                .transition_type(gtk::RevealerTransitionType::SlideRight)
                .transition_duration(if look().animations { 160 } else { 0 })
                .build();
            content.append(&name);
            let button = self.page_button(page, &content);
            button.set_group(buttons.first().map(|(_, first)| first));
            button.connect_active_notify(move |button| name.set_reveal_child(button.is_active()));
            frame.append(&button);
            buttons.push((page, button));
        }
        (frame, buttons)
    }

    fn navigation(self: &Rc<Self>, form: WindowMode) -> (gtk::Box, Vec<(Page, gtk::ToggleButton)>) {
        let frame = column(6.0);
        frame.add_css_class("sidebar");

        let brand = line(8.0);
        let name = label(TITLE, &["brand", "wide"]);
        name.set_hexpand(true);
        name.set_margin_start(px(8.0));
        brand.append(&name);
        let app = Rc::clone(self);
        let close = icon_button("close", "Close (Esc)", move || app.close());
        // The first button gets the focus on its own, and Enter must not close the window.
        close.set_focusable(false);

        let pages = column(6.0);
        pages.set_vexpand(true);
        let mut buttons: Vec<(Page, gtk::ToggleButton)> = Vec::new();
        for page in Page::ALL {
            let content = line(12.0);
            content.append(&icon(page.symbol()));
            content.append(&label(page.name(), &["wide"]));
            let item = self.page_button(page, &content);
            item.set_group(buttons.first().map(|(_, first)| first));
            if page == Page::Activity {
                pages.append(&gtk::Box::builder().vexpand(true).build());
            }
            pages.append(&item);
            buttons.push((page, item));
        }

        // An ordinary window is moved by its empty parts, because it has no title bar.
        let movable = |child: &gtk::Box| -> gtk::Widget {
            if form == WindowMode::Overlay {
                child.clone().upcast()
            } else {
                gtk::WindowHandle::builder().child(child).build().upcast()
            }
        };
        // The brand wants to grow inside the sidebar, not together with it.
        frame.set_hexpand(false);
        brand.set_margin_bottom(px(10.0));
        brand.append(&close);
        frame.append(&movable(&brand));
        frame.append(&pages);
        (frame, buttons)
    }

    /// The line at the bottom that says what is going on. It is only there when there is something to say.
    fn status(self: &Rc<Self>) -> Status {
        let frame = column(8.0);
        frame.add_css_class("status");
        let row = line(12.0);
        let text = paragraph("", &[]);
        text.set_hexpand(true);
        row.append(&text);
        let app = Rc::clone(self);
        let show = text_button("Show", &[], move || app.go(Page::Activity));
        row.append(&show);
        let app = Rc::clone(self);
        let stop = text_button("Stop", &["danger"], move || app.stop());
        row.append(&stop);
        let app = Rc::clone(self);
        let dismiss = icon_button("close", "Hide this message", move || {
            if app.tells_of_failure() {
                app.put_away();
            }
            app.hush();
        });
        dismiss.set_valign(Align::Start);
        row.append(&dismiss);
        frame.append(&row);
        let progress = gtk::ProgressBar::new();
        frame.append(&progress);
        Status { frame, text, progress, show, stop, dismiss }
    }

    /// Whether the line at the bottom is about a job that did not work, which is explained on another page.
    fn tells_of_failure(&self) -> bool {
        let (notice, finished) = (self.notice.borrow(), self.finished.borrow());
        let is_about_it =
            |notice: &Notice| finished.as_ref().is_some_and(|finished| finished.problem.title == notice.text);
        self.page.get() != Page::Activity && notice.as_ref().is_some_and(is_about_it)
    }

    pub(super) fn update_status(&self) {
        let view = self.view.borrow();
        let Some(view) = &*view else { return };
        let status = &view.status;
        let job = self.job.borrow();
        let notice = self.notice.borrow();
        let is_shown =
            job.is_some() || self.finished.borrow().is_some() || self.data.borrow().prepared.is_some();
        for (page, button) in &view.buttons {
            if *page == Page::Activity {
                button.set_visible(is_shown);
            }
        }
        // The page of the job says all of this itself, and better.
        let is_on_page = self.page.get() == Page::Activity;
        status.frame.set_visible((job.is_some() && !is_on_page) || (job.is_none() && notice.is_some()));
        for widget in [status.progress.upcast_ref::<gtk::Widget>(), status.stop.upcast_ref()] {
            widget.set_visible(job.is_some());
        }
        status.show.set_visible(job.is_some() || self.tells_of_failure());
        status.dismiss.set_visible(job.is_none());
        let is_bad = job.is_none() && notice.as_ref().is_some_and(|notice| notice.bad);
        if is_bad {
            status.text.add_css_class("bad")
        } else {
            status.text.remove_css_class("bad")
        }
        if let Some(job) = &*job {
            let state = job.live.lock();
            status.text.set_label(&format!("{}  ·  {}", job.title, super::activity::sentence(&state)));
            status.stop.set_sensitive(!job.cancel.is_cancelled() && !state.is_critical);
            // Steps without a number of their own would make the bar stand still.
            if state.step_fraction().is_some() || state.steps.len() > 1 {
                status.progress.set_fraction(state.progress().max(0.01));
            } else {
                status.progress.pulse();
            }
        } else if let Some(notice) = &*notice {
            status.text.set_label(&notice.text);
        }
    }

    fn shortcuts(self: &Rc<Self>) -> gtk::EventControllerKey {
        let keys = gtk::EventControllerKey::new();
        let app = Rc::clone(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
            let number = key.to_unicode().and_then(|key| key.to_digit(10)).map(|number| number as usize);
            match key {
                gdk::Key::Escape => {
                    if !app.close_sheet() {
                        app.close();
                    }
                }
                gdk::Key::q if control => app.quit(),
                // The page behind a question stays as it is.
                _ if app.has_sheet() => return glib::Propagation::Proceed,
                gdk::Key::comma if control => app.go(Page::Settings),
                gdk::Key::r if control => app.check(),
                gdk::Key::f if control => app.search_programs(),
                gdk::Key::b if control => app.build_again(),
                gdk::Key::o if control => app.open_configuration(),
                _ if control => {
                    let page = number.and_then(|number| Page::ALL.get(number.checked_sub(1)?));
                    match page.filter(|page| !page.is_last()) {
                        Some(page) => app.go(*page),
                        None => return glib::Propagation::Proceed,
                    }
                }
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        keys
    }

    pub(super) fn close(&self) {
        self.wanted.set(None);
        if let Some(view) = self.view.take() {
            view.leave();
        }
    }

    /// Whether there is a window, even if it makes room for another one at the moment.
    pub(super) fn has_window(&self) -> bool {
        self.view.borrow().is_some()
    }

    /// Whether there is anything to look at, focused or not.
    pub(super) fn is_visible(&self) -> bool {
        self.view.borrow().as_ref().is_some_and(|view| view.window.is_visible())
    }

    pub(super) fn is_focused(&self) -> bool {
        // Only ordinary windows learn from the desktop whether they are active.
        let floats = self.floats();
        let view = self.view.borrow();
        view.as_ref().is_some_and(|view| view.window.is_visible() && (floats || view.window.is_active()))
    }

    pub(super) fn go(self: &Rc<Self>, page: Page) {
        self.page.set(page);
        self.refresh();
        if let Some(view) = &*self.view.borrow() {
            for (other, button) in &view.buttons {
                button.set_active(*other == page);
            }
            // Pages that are away do not change with the data, so they must not keep anything that moves.
            for (other, content) in &view.pages {
                if *other != page {
                    clear(content);
                }
            }
            view.stack.set_visible_child_name(page.name());
        }
    }

    /// Brings the visible page in line with the data.
    pub(super) fn refresh(self: &Rc<Self>) {
        self.update_status();
        let page = {
            let view = self.view.borrow();
            let Some(view) = &*view else { return };
            let page = view.pages.iter().find(|(page, _)| *page == self.page.get()).cloned();
            page.map(|(page, content)| (page, content, view.dock.clone()))
        };
        if let Some((page, content, dock)) = page {
            if content.first_child().is_some() && self.is_pressed() {
                self.refresh_later();
                return;
            }
            let focus = focus_path(&dock);
            clear(&dock);
            keep_position(&content, || page.fill()(self, &content));
            if self.form() == WindowMode::Panel {
                hide_name(content.upcast_ref(), page);
            }
            dock.set_visible(dock.first_child().is_some());
            if let Some(focus) = focus {
                follow(&dock, &focus);
            }
        }
    }

    /// Whether a button of the mouse is down. A button that is replaced now would never notice the click.
    fn is_pressed(&self) -> bool {
        let view = self.view.borrow();
        let Some(surface) = view.as_ref().and_then(|view| view.window.surface()) else { return false };
        let pointer = surface.display().default_seat().and_then(|seat| seat.pointer());
        let state = pointer.and_then(|pointer| surface.device_position(&pointer)).map(|(_, _, state)| state);
        state.is_some_and(|state| state.contains(gdk::ModifierType::BUTTON1_MASK))
    }

    /// Brings the page in line as soon as the button of the mouse is up again.
    fn refresh_later(self: &Rc<Self>) {
        if self.waits.replace(true) {
            return;
        }
        let app = Rc::clone(self);
        let was_up = Cell::new(false);
        glib::timeout_add_local(LET_GO, move || {
            // The click itself comes a little after the button is up.
            if app.is_pressed() || !was_up.replace(true) {
                return glib::ControlFlow::Continue;
            }
            app.waits.set(false);
            app.refresh();
            glib::ControlFlow::Break
        });
    }

    /// Puts something into the bar below the page.
    pub(super) fn dock(&self, content: &impl IsA<gtk::Widget>) {
        if let Some(view) = &*self.view.borrow() {
            view.dock.append(content);
        }
    }

    /// Shows something on top of the panel.
    pub(super) fn open_sheet(self: &Rc<Self>, content: &impl IsA<gtk::Widget>, width: f32) {
        let view = self.view.borrow();
        let Some(view) = &*view else { return };
        let layer = gtk::Overlay::new();
        let scrim = gtk::Box::builder().css_classes(["scrim"]).build();
        let click = gtk::GestureClick::new();
        let app = Rc::clone(self);
        click.connect_released(move |_, _, _, _| {
            app.close_sheet();
        });
        scrim.add_controller(click);
        layer.set_child(Some(&scrim));
        // Asked on every layout, so that a sheet never gets wider than wanted or larger than the panel, whatever is
        // in it. Long text would otherwise pull it apart.
        layer.connect_get_child_position(glib::clone!(
            #[weak(rename_to = panel)]
            view.panel,
            #[upgrade_or]
            None,
            move |layer, content| {
                let edge = px(32.0);
                let (least, ..) = content.measure(gtk::Orientation::Horizontal, -1);
                let width = px(width).min(panel.width() - edge).max(least);
                let (least, wanted, ..) = content.measure(gtk::Orientation::Vertical, width);
                let height = wanted.min(panel.height() - edge).max(least);
                let (x, y) = ((layer.width() - width) / 2, (layer.height() - height) / 2);
                Some(gdk::Rectangle::new(x, y, width, height))
            }
        ));
        layer.add_overlay(content);
        layer.set_measure_overlay(content, false);
        let before = gtk::prelude::GtkWindowExt::focus(&view.window);
        view.overlay.add_overlay(&layer);
        // Tab stays inside the sheet.
        view.panel.set_can_focus(false);
        content.child_focus(gtk::DirectionType::TabForward);
        view.sheets.borrow_mut().push(Sheet { layer, before });
    }

    fn has_sheet(&self) -> bool {
        self.view.borrow().as_ref().is_some_and(|view| !view.sheets.borrow().is_empty())
    }

    /// Closes the topmost sheet and says whether there was one.
    pub(super) fn close_sheet(&self) -> bool {
        let view = self.view.borrow();
        let Some(view) = &*view else { return false };
        let sheet = view.sheets.borrow_mut().pop();
        if let Some(sheet) = &sheet {
            view.overlay.remove_overlay(&sheet.layer);
            view.panel.set_can_focus(view.sheets.borrow().is_empty());
            if let Some(before) = &sheet.before {
                before.grab_focus();
            }
        }
        sheet.is_some()
    }

    /// Makes room for a window of another program, such as a file dialog, a browser or a password prompt. It would
    /// open behind the overlay. The returned function brings the panel back.
    pub(super) fn step_aside(self: &Rc<Self>) -> impl FnOnce() + use<> {
        let hold = self.gtk.hold();
        let hidden = self.floats()
            && self.view.borrow().as_ref().is_some_and(|view| {
                let visible = view.window.is_visible();
                view.window.set_visible(false);
                visible
            });
        let app = Rc::clone(self);
        move || {
            if hidden {
                app.show();
            }
            drop(hold);
        }
    }
}

/// What a page has room for: whether the sidebar shows symbols only, whether controls go below their words, and whether
/// there is room for one more column.
fn room(form: WindowMode, width: f32) -> (bool, bool, bool) {
    let compact = width < pxf(COMPACT);
    let rest = if form == WindowMode::Panel { width } else { width - sidebar_width(compact) as f32 };
    (compact, rest < pxf(NARROW), rest > pxf(WIDE))
}

fn sidebar_width(compact: bool) -> i32 {
    px(if compact { 60.0 } else { 204.0 })
}

/// Shows only the symbols where there is not enough room for words.
fn set_compact(navigation: &gtk::Box, compact: bool) {
    fn visit(widget: &gtk::Widget, compact: bool) {
        if widget.has_css_class("wide") {
            widget.set_visible(!compact);
        }
        if let Some(button) = widget.downcast_ref::<gtk::Button>()
            && let Some(content) = button.child()
        {
            let left = button.has_css_class("nav") && !compact;
            content.set_halign(if left { Align::Start } else { Align::Center });
        }
        let mut child = widget.first_child();
        while let Some(current) = child {
            visit(&current, compact);
            child = current.next_sibling();
        }
    }
    if compact {
        navigation.add_css_class("compact")
    } else {
        navigation.remove_css_class("compact")
    }
    navigation.set_width_request(sidebar_width(compact));
    visit(navigation.upcast_ref(), compact);
}

/// Fills a page anew without moving it, and puts the keyboard back to where it was.
fn keep_position(content: &gtk::Box, fill: impl FnOnce()) {
    let scroller = content.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>();
    let position = scroller.as_ref().map(|scroller| scroller.vadjustment().value());
    let focus = focus_path(content);
    fill();
    if let Some(focus) = focus {
        follow(content, &focus);
    }
    if let (Some(scroller), Some(position)) = (scroller, position)
        && position > 0.0
    {
        glib::idle_add_local_once(move || scroller.vadjustment().set_value(position));
    }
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

/// Logical size of the monitor that shows the window. Unknown until the desktop has said which one that is.
fn monitor_of(window: &gtk::ApplicationWindow) -> Option<(i32, i32)> {
    let surface = window.surface()?;
    size_of(&surface.display().monitor_at_surface(&surface)?)
}

fn first_monitor() -> Option<(i32, i32)> {
    size_of(&gdk::Display::default()?.monitors().item(0).and_downcast()?)
}

fn size_of(monitor: &gdk::Monitor) -> Option<(i32, i32)> {
    let area = monitor.geometry();
    (area.width() > 0 && area.height() > 0).then(|| (area.width(), area.height()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_grows_slowly_and_in_whole_pixels() {
        assert_eq!(automatic_scale(1080), 1.0);
        assert!(automatic_scale(2160) < 1.3);
        for height in [600, 768, 1080, 1200, 1440, 1600, 2160] {
            let text = whole_text(automatic_scale(height)) * BODY;
            assert!((text - text.round()).abs() < 0.001, "{height}");
        }
    }

    #[test]
    fn the_window_fits_on_every_monitor() {
        assert_eq!(window_size(Size::Medium, (2560, 1440)), (1659, 1037));
        // A very wide monitor does not make the lines longer.
        assert_eq!(window_size(Size::Medium, (5120, 1440)), (1659, 1037));
        for monitor in [(800, 600), (1024, 768), (1366, 768), (1920, 1080), (3840, 2160)] {
            for size in [Size::Small, Size::Medium, Size::Large] {
                let (width, height) = window_size(size, monitor);
                assert!(width < monitor.0 && height < monitor.1, "{monitor:?}");
            }
        }
    }
}
