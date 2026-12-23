//! All settings on one page. Every change applies and is saved at once.

use std::rc::Rc;

use gtk::prelude::*;

use super::{
    App,
    widgets::{Section, choice, clear, label, px, segments, setting, toggle},
};
use crate::{
    NAME, TITLE,
    config::{Appearance, Corners, Programs, Settings, Size, WindowMode},
    paths,
    theme::{self, Source},
};

pub fn fill(app: &Rc<App>, content: &gtk::Box) {
    clear(content);
    content.append(&label("Settings", &["title"]));
    updates_section(app, content);
    configuration_section(app, content);
    look_section(app, content);
    let version = format!("{TITLE} {}  ·  {}", env!("CARGO_PKG_VERSION"), paths::display(&Settings::path()));
    let about = label(&version, &["caption"]);
    about.set_selectable(true);
    content.append(&about);
}

/// The usual choices, plus whatever the settings file says.
fn with_current<T: Copy + PartialEq>(usual: &[T], current: T) -> (Vec<T>, usize) {
    let mut options = usual.to_vec();
    if !options.contains(&current) {
        options.push(current);
    }
    let chosen = options.iter().position(|option| *option == current).unwrap_or(0);
    (options, chosen)
}

fn updates_section(app: &Rc<App>, page: &gtk::Box) {
    let section = Section::new(page, "Updates");
    let updates = app.settings.borrow().updates.clone();
    let changing = Rc::clone(app);
    let check =
        toggle(updates.check, move |is_on| changing.change(|settings| settings.updates.check = is_on));
    let words = "When you open the window and the last time is more than an hour ago";
    section.add(&setting("Look for updates", words, &check));
    let changing = Rc::clone(app);
    let exact = toggle(updates.exact, move |is_on| {
        changing.change(|settings| settings.updates.exact = is_on);
        if is_on { changing.look_closer() } else { changing.stop_looking_ahead() }
    });
    let words = "Downloads the new sources in the background and lets Nix work out every package";
    section.add(&setting("Exact list of packages", words, &exact));
}

fn configuration_section(app: &Rc<App>, page: &gtk::Box) {
    let section = Section::new(page, "Configuration");
    let settings = app.settings.borrow().clone();
    let place = app.data.borrow().place.clone();
    let folder = place.as_ref().map(|place| paths::display(&place.folder)).unwrap_or_default();
    let host = place.map(|place| place.host).unwrap_or_default();
    let field = |text: &str, found: &str, set: fn(&mut Settings, String)| {
        let entry = gtk::Entry::builder().text(text).placeholder_text(found).width_request(px(260.0)).build();
        let changing = Rc::clone(app);
        let apply = move |text: String| {
            changing.change(|settings| set(settings, text));
            changing.preview.replace(None);
            changing.load(false);
        };
        let shown = text.to_string();
        // Only when somebody is done, because half a path is no path.
        entry.connect_activate(move |entry| {
            let text = entry.text().trim().to_string();
            if text != shown {
                apply(text);
            }
        });
        entry
    };
    let words = if folder.is_empty() {
        "Not found. Write down where your flake.nix is and press Enter"
    } else {
        "Found on its own. Write another one and press Enter to change it"
    };
    let entry =
        field(&settings.configuration.folder, &folder, |settings, text| settings.configuration.folder = text);
    section.add(&setting("Folder", words, &entry));
    let entry =
        field(&settings.configuration.host, &host, |settings, text| settings.configuration.host = text);
    section.add(&setting("Computer", "Its name in the flake", &entry));
    let entry = field(&settings.programs.source, "", |settings, text| {
        settings.programs.source = if text.is_empty() { Programs::default().source } else { text };
    });
    section.add(&setting("New programs come from", "A channel of Nixpkgs, such as nixos-unstable", &entry));
}

fn look_section(app: &Rc<App>, page: &gtk::Box) {
    let section = Section::new(page, "Look");
    let ui = app.settings.borrow().ui.clone();
    let changing = Rc::clone(app);
    let window =
        segments(&["Floating", "Window"], usize::from(ui.window == WindowMode::Window), move |index| {
            changing.change(|settings| settings.ui.window = [WindowMode::Overlay, WindowMode::Window][index]);
        });
    let floats = gtk4_layer_shell::is_supported();
    window.set_sensitive(floats);
    let words = if floats {
        "Floats above everything, or is a window like any other"
    } else {
        "This desktop has no way to float above everything, so it stays a window"
    };
    section.add(&setting("Window", words, &window));

    let (options, chosen) = with_current(&[0, 80, 90, 100, 110, 125, 150, 175, 200], ui.scale);
    let names: Vec<String> =
        options.iter().map(|size| if *size == 0 { "Automatic".into() } else { format!("{size}%") }).collect();
    let sizing = Rc::clone(app);
    let size = choice(&names.iter().map(String::as_str).collect::<Vec<_>>(), chosen, move |index| {
        sizing.change(|settings| settings.ui.scale = options[index]);
    });
    section.add(&setting("Scale", "How large text and controls are. Automatic follows the monitor", &size));

    let sizes = [Size::Small, Size::Medium, Size::Large];
    let chosen = sizes.iter().position(|size| *size == ui.size).unwrap_or(0);
    let resizing = Rc::clone(app);
    let room = segments(&["Small", "Medium", "Large"], chosen, move |index| {
        resizing.change(|settings| settings.ui.size = sizes[index]);
    });
    section.add(&setting("Window size", "How much of the monitor it takes", &room));

    let looks = [Appearance::Auto, Appearance::Dark, Appearance::Light];
    let chosen = looks.iter().position(|look| *look == ui.appearance).unwrap_or(0);
    let coloring = Rc::clone(app);
    let colors = segments(&["Automatic", "Dark", "Light"], chosen, move |index| {
        coloring.change(|settings| settings.ui.appearance = looks[index]);
    });
    let source = app.theme.borrow().source;
    let words = match source {
        Source::BuiltIn => "Automatic follows Noctalia or the desktop",
        Source::Shared | Source::Template => "Automatic follows Noctalia, which is in use right now",
    };
    section.add(&setting("Colors", words, &colors));

    let shapes = [Corners::Auto, Corners::Square, Corners::Rounded, Corners::Extra];
    let chosen = shapes.iter().position(|shape| *shape == ui.corners).unwrap_or(0);
    let shaping = Rc::clone(app);
    let corners = segments(&["Automatic", "Square", "Round", "Extra"], chosen, move |index| {
        shaping.change(|settings| settings.ui.corners = shapes[index]);
    });
    section.add(&setting("Corners", "Automatic follows Noctalia", &corners));

    if theme::has_noctalia() && source != Source::Template {
        let connect = gtk::Button::builder().label("Connect").css_classes(["primary"]).build();
        let connecting = Rc::clone(app);
        connect.connect_clicked(move |button| match theme::connect() {
            Ok(()) => {
                button.set_label("Connected");
                button.set_sensitive(false);
            }
            Err(error) => connecting.tell(format!("{error:#}"), true),
        });
        let words = format!(
            "Adds {NAME}.toml and a template to {}, so that all colors follow at once",
            paths::display(&theme::noctalia_dir())
        );
        section.add(&setting("Noctalia colors", &words, &connect));
    }
}
