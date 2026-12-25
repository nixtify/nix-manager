//! The window in its three forms: floating above everything, an ordinary one, or a panel at the side of the screen.

use std::{cell::Cell, rc::Rc};

use gtk::{Align, gdk, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use super::{
    App, SIZE,
    bar::Dock,
    look,
    messages::Messages,
    motion::{Spring, run},
    page::{Page, Pages, What},
    sheets::Sheets,
    sidebar::{self, Sidebar},
    spot::Spot,
    style::BODY,
    widgets::{column, line, px, pxf, set_narrow},
};
use crate::{
    NAME, TITLE,
    config::{Side, Size, WindowMode},
    theme::Theme,
};

/// A window that is wider than this for its height has long lines and empty corners.
const WIDEST: f32 = 16.0 / 10.0;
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

pub struct View {
    pub window: gtk::ApplicationWindow,
    /// What this window is. The setting may already say something else.
    pub form: WindowMode,
    side: Side,
    slide: Rc<Slide>,
    pub overlay: gtk::Overlay,
    pub panel: gtk::ScrolledWindow,
    pub sidebar: Sidebar,
    pub pages: Rc<Pages>,
    pub messages: Messages,
    pub dock: Dock,
    /// The place for the job in a window without a sidebar.
    pub spot: Rc<Spot>,
    pub sheets: Sheets,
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
            let positions = app.view.borrow().as_ref().map(|view| view.pages.positions()).unwrap_or_default();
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
            if let Some(view) = &*app.view.borrow() {
                view.pages.go_back_to(positions);
            }
            drop(hold);
        });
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
        self.find_dots();
        let is_panel = form == WindowMode::Panel;
        let sidebar = if is_panel { Sidebar::strip(self) } else { Sidebar::list(self, form) };
        // The pages are written right away, and should fit without being written twice.
        let inner = if is_panel { panel_width(monitor_width) } else { width } as f32;
        let (compact, narrow, wide) = room(form, inner);
        sidebar.set_compact(self, compact);
        super::NARROW.set(narrow);
        super::WIDE.set(wide);

        let pages = Rc::new(Pages::new(self.theme.borrow().animations));
        let messages = Messages::new();
        let above = gtk::Overlay::builder().child(&pages.stack).build();
        above.add_overlay(&messages.place);
        let spot = Rc::new(Spot::new(self));
        spot.set_small(true);
        let dock = Dock::new(&spot.widget);
        let body = column(0.0);
        body.append(&above);
        body.append(&dock.widget);

        let frame = if is_panel { column(0.0) } else { line(0.0) };
        frame.append(&sidebar.widget);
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
            sidebar,
            pages,
            messages,
            dock,
            spot,
            sheets: Sheets::default(),
        };
        if is_panel && look().animations {
            view.slide_in();
        }
        #[cfg(debug_assertions)]
        {
            super::film::start(view.panel.upcast_ref());
            super::places::watch(&view.window);
        }
        self.view.replace(Some(view));
        self.go(self.page.get());
        self.show_messages();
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
        view.sidebar.set_compact(self, compact);
        view.dock.fit();
        let is_other = super::NARROW.replace(narrow) != narrow;
        if is_other {
            set_narrow(view.pages.stack.upcast_ref(), narrow);
        }
        if super::WIDE.replace(wide) != wide || is_other {
            // Later, because this runs while the window is being laid out.
            let app = Rc::clone(self);
            glib::idle_add_local_once(move || app.changed(What::ALL));
        }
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

    /// Opens a page in the browser.
    pub(super) fn open_page(self: &Rc<Self>, address: &str) {
        // Descriptions come from the internet, so only ordinary web pages are opened.
        if !address.starts_with("https://") && !address.starts_with("http://") {
            return;
        }
        let come_back = self.step_aside();
        let app = Rc::clone(self);
        gtk::UriLauncher::new(address).launch(
            gtk::Window::NONE,
            gtk::gio::Cancellable::NONE,
            move |result| {
                if let Err(error) = result {
                    come_back();
                    app.tell(format!("Cannot open the page: {error}"), true);
                }
                // The browser is what somebody wants to see now, so the panel stays away.
            },
        );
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
    let rest = if form == WindowMode::Panel { width } else { width - sidebar::width(compact) as f32 };
    (compact, rest < pxf(NARROW), rest > pxf(WIDE))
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
