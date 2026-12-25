//! The way to the pages: a list at the left of the window, or a row of symbols at the top of the side panel.

use std::rc::Rc;

use gtk::{Align, prelude::*};

use super::{
    App, look,
    page::Page,
    spot::Spot,
    style,
    widgets::{column, describe, icon, icon_button, label, line, px, set_class},
};
use crate::{TITLE, config::WindowMode};

pub struct Sidebar {
    pub widget: gtk::Box,
    buttons: Vec<(Page, gtk::ToggleButton)>,
    /// The side panel has none. There, the bar at the bottom has room for the job.
    spot: Option<Rc<Spot>>,
}

impl Sidebar {
    /// Everything below each other, with the settings at the bottom.
    pub fn list(app: &Rc<App>, form: WindowMode) -> Self {
        let widget = column(6.0);
        widget.add_css_class("sidebar");
        widget.set_widget_name("sidebar");
        let brand = line(8.0);
        let name = label(TITLE, &["brand", "wide"]);
        name.set_hexpand(true);
        name.set_margin_start(px(8.0));
        brand.append(&name);
        let closing = Rc::clone(app);
        let close = icon_button("close", "Close (Esc)", move || closing.close());
        // The first button gets the focus on its own, and Enter must not close the window.
        close.set_focusable(false);
        // The brand wants to grow inside the sidebar, not together with it.
        widget.set_hexpand(false);
        brand.set_margin_bottom(px(10.0));
        brand.append(&close);
        // An ordinary window is moved by its empty parts, because it has no title bar.
        if form == WindowMode::Overlay {
            widget.append(&brand);
        } else {
            widget.append(&gtk::WindowHandle::builder().child(&brand).build());
        }

        let spot = Rc::new(Spot::new(app));
        let mut buttons: Vec<(Page, gtk::ToggleButton)> = Vec::new();
        for page in Page::ALL {
            if page == Page::Activity {
                widget.append(&gtk::Box::builder().vexpand(true).build());
                spot.widget.set_group(buttons.first().map(|(_, first)| first));
                widget.append(&spot.widget);
                buttons.push((page, spot.widget.clone()));
                continue;
            }
            let content = line(12.0);
            content.append(&icon(page.symbol()));
            content.append(&label(page.name(), &["wide"]));
            let button = button(app, page, &content);
            button.set_group(buttons.first().map(|(_, first)| first));
            widget.append(&button);
            buttons.push((page, button));
        }
        Self { widget, buttons, spot: Some(spot) }
    }

    /// A row of symbols, and the name of the page that is open.
    pub fn strip(app: &Rc<App>) -> Self {
        // With all pages and the longest name in it, there is no room to spare.
        let widget = line(0.0);
        widget.add_css_class("strip");
        widget.set_widget_name("sidebar");
        let mut buttons: Vec<(Page, gtk::ToggleButton)> = Vec::new();
        for page in Page::ALL {
            if page == Page::Activity {
                widget.append(&gtk::Box::builder().hexpand(true).build());
                continue;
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
            let button = button(app, page, &content);
            button.set_group(buttons.first().map(|(_, first)| first));
            button.connect_active_notify(move |button| name.set_reveal_child(button.is_active()));
            widget.append(&button);
            buttons.push((page, button));
        }
        Self { widget, buttons, spot: None }
    }

    /// Marks the page that is open, and shows those that the settings do not leave out.
    pub fn choose(&self, app: &App, page: Page) {
        let here = app.pages_here();
        for (other, button) in &self.buttons {
            button.set_active(*other == page);
            // The place of the job says on its own whether it is there.
            if !other.is_last() {
                button.set_visible(here.contains(other));
            }
        }
        self.name_keys(app);
    }

    /// Says which keys lead to the pages, and what their names are where they do not stand beside the symbol.
    fn name_keys(&self, app: &App) {
        let has_names = self.spot.is_some() && !self.widget.has_css_class("compact");
        for (page, button) in &self.buttons {
            if let Some(keys) = app.keys_to(*page) {
                let hint = if has_names { keys } else { format!("{} ({keys})", page.name()) };
                button.set_tooltip_text(Some(&hint));
            }
        }
    }

    pub fn update(&self, app: &App) {
        if let Some(spot) = &self.spot {
            spot.update(app);
        }
    }

    /// Shows only the symbols where there is not enough room for words.
    pub fn set_compact(&self, app: &App, is_compact: bool) {
        let Some(spot) = &self.spot else { return };
        spot.set_small(is_compact);
        set_class(&self.widget, "compact", is_compact);
        self.widget.set_width_request(width(is_compact));
        for (_, button) in &self.buttons {
            if let Some(content) = button.child() {
                content.set_halign(if is_compact { Align::Center } else { Align::Start });
            }
        }
        self.name_keys(app);
        hide_words(self.widget.upcast_ref(), is_compact);
    }
}

pub fn width(is_compact: bool) -> i32 {
    px(if is_compact { style::SIDEBAR.0 } else { style::SIDEBAR.1 })
}

fn hide_words(widget: &gtk::Widget, is_hidden: bool) {
    if widget.has_css_class("wide") {
        widget.set_visible(!is_hidden);
    }
    let children = std::iter::successors(widget.first_child(), WidgetExt::next_sibling);
    children.for_each(|child| hide_words(&child, is_hidden));
}

/// The button of a page, without what is in it.
fn button(app: &Rc<App>, page: Page, content: &gtk::Box) -> gtk::ToggleButton {
    let button = gtk::ToggleButton::builder().child(content).css_classes(["nav"]).build();
    describe(&button, page.name());
    let app = Rc::clone(app);
    button.connect_clicked(move |_| app.go(page));
    button
}
