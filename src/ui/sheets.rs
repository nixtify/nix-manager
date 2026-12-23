//! Small panels on top of the page, for questions and short forms.

use std::rc::Rc;

use gtk::prelude::*;

use super::{
    App,
    widgets::{background, button, clear, column, label, line, paragraph, px, spinner, text_button},
};
use crate::engine::splash;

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
    let row = line(8.0);
    row.set_halign(gtk::Align::End);
    row.set_margin_top(px(4.0));
    let closing = Rc::clone(app);
    row.append(&text_button("Cancel", &["ghost"], move || {
        closing.close_sheet();
    }));
    let closing = Rc::clone(app);
    row.append(&text_button(action, &[kind], move || {
        closing.close_sheet();
        confirmed();
    }));
    sheet.append(&row);
    app.open_sheet(&sheet, 400.0);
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
    waiting.append(&label("Drawing it", &["dim"]));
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
                    let text = paragraph(&format!("There is no picture of it: {error}"), &["dim"]);
                    text.set_vexpand(true);
                    room.append(&text);
                }
            }
        },
    );
}
