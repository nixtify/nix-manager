//! Small panels on top of the page, for questions and short forms.

use std::{cell::RefCell, rc::Rc};

use gtk::{gdk, glib, prelude::*};

use super::{
    App,
    widgets::{background, button, clear, column, label, line, paragraph, px, spinner, text_button},
};
use crate::engine::splash;

struct Sheet {
    layer: gtk::Overlay,
    /// What had the focus before, so that the keyboard goes on from there afterwards.
    before: Option<gtk::Widget>,
}

/// The sheets that are open in a window, the topmost last.
#[derive(Default)]
pub struct Sheets(RefCell<Vec<Sheet>>);

impl App {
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
        view.sheets.0.borrow_mut().push(Sheet { layer, before });
    }

    pub(super) fn has_sheet(&self) -> bool {
        self.view.borrow().as_ref().is_some_and(|view| !view.sheets.0.borrow().is_empty())
    }

    /// Closes the topmost sheet and says whether there was one.
    pub(super) fn close_sheet(&self) -> bool {
        let view = self.view.borrow();
        let Some(view) = &*view else { return false };
        let sheet = view.sheets.0.borrow_mut().pop();
        if let Some(sheet) = &sheet {
            view.overlay.remove_overlay(&sheet.layer);
            view.panel.set_can_focus(view.sheets.0.borrow().is_empty());
            if let Some(before) = &sheet.before {
                before.grab_focus();
            }
        }
        sheet.is_some()
    }
}

/// An empty sheet. Fill it and pass it to `App::open_sheet` together with its width.
pub fn sheet(title: &str) -> gtk::Box {
    let sheet = column(14.0);
    sheet.add_css_class("sheet");
    sheet.append(&paragraph(title, &["heading"]));
    sheet
}

/// Asks before something that cannot be undone. `action` says what happens, so never "OK" or "Yes".
pub fn confirm(app: &Rc<App>, title: &str, text: &str, action: &str, confirmed: impl Fn() + 'static) {
    question(app, title, text, action, "danger", confirmed);
}

/// Asks before something that can be undone, but that nobody should do by accident.
pub fn ask(app: &Rc<App>, title: &str, text: &str, action: &str, confirmed: impl Fn() + 'static) {
    question(app, title, text, action, "primary", confirmed);
}

fn question(
    app: &Rc<App>,
    title: &str,
    text: &str,
    action: &str,
    kind: &str,
    confirmed: impl Fn() + 'static,
) {
    let sheet = sheet(title);
    sheet.append(&paragraph(text, &["dim"]));
    answers(app, &sheet, "Cancel", (action, kind), confirmed);
    app.open_sheet(&sheet, 400.0);
}

/// Adds two buttons to a sheet: one that only closes it, and one that does something, with the class for its look.
pub fn answers(
    app: &Rc<App>,
    sheet: &gtk::Box,
    no: &str,
    (yes, kind): (&str, &str),
    confirmed: impl Fn() + 'static,
) {
    let row = line(8.0);
    row.set_halign(gtk::Align::End);
    row.set_margin_top(px(4.0));
    let closing = Rc::clone(app);
    row.append(&text_button(no, &["ghost"], move || {
        closing.close_sheet();
    }));
    let closing = Rc::clone(app);
    row.append(&text_button(yes, &[kind], move || {
        closing.close_sheet();
        confirmed();
    }));
    sheet.append(&row);
}

/// Shows a picture of a boot splash, and can use it from the next start on.
pub fn splash_button(app: &Rc<App>, theme: &str) -> gtk::Button {
    let (asking, theme) = (Rc::clone(app), theme.to_string());
    button("monitor", "Preview", &[], move || splash(&asking, &theme))
}

fn splash(app: &Rc<App>, theme: &str) {
    let sheet = sheet(&format!("Boot splash “{theme}”"));
    let room = column(8.0);
    room.set_size_request(-1, px(270.0));
    room.set_valign(gtk::Align::Fill);
    let waiting = line(10.0);
    waiting.set_halign(gtk::Align::Center);
    waiting.set_vexpand(true);
    waiting.append(&spinner());
    waiting.append(&label("Drawing the picture", &["dim"]));
    room.append(&waiting);
    sheet.append(&room);
    let row = line(8.0);
    row.set_halign(gtk::Align::End);
    let closing = Rc::clone(app);
    row.append(&text_button("Close", &["ghost"], move || {
        closing.close_sheet();
    }));
    let (setting, name) = (Rc::clone(app), theme.to_string());
    let using = text_button("Use from the next start", &["primary"], move || {
        setting.close_sheet();
        setting.set_splash(&name);
    });
    using.set_sensitive(!app.is_working());
    row.append(&using);
    sheet.append(&row);
    app.open_sheet(&sheet, 520.0);
    let name = theme.to_string();
    background(
        move || splash::picture(&name),
        move |result| {
            clear(&room);
            match result {
                Ok(path) => {
                    let picture = gtk::Picture::for_filename(path);
                    picture.set_vexpand(true);
                    picture.set_content_fit(gtk::ContentFit::Contain);
                    room.append(&picture);
                }
                Err(error) => {
                    let text = paragraph(&format!("No preview: {error}"), &["dim"]);
                    text.set_vexpand(true);
                    room.append(&text);
                }
            }
        },
    );
}
