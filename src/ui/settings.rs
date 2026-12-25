//! All settings on one page. Every change applies and is saved at once.

use std::rc::Rc;

use gtk::prelude::*;

use super::{
    App, drawings,
    logo::Logo,
    widgets::{
        Section, choice, clear, column, columns, describe, label, line, paragraph, px, segments, setting,
        text_button, toggle,
    },
};
use crate::{
    NAME, TITLE,
    config::{Appearance, Corners, Detail, Emblem, Programs, Settings, Side, Size, Style, WindowMode},
    paths,
    theme::{self, Source},
};

/// Says that somebody is typing here and has not saved it.
const UNSAVED: &str = "unsaved";
/// One column gets no wider than this at 100%, so that controls stay close to their words.
const WIDEST: f32 = 680.0;

pub fn fill(app: &Rc<App>, content: &gtk::Box) {
    // News from elsewhere must not wipe out what somebody types.
    let focus = content.root().and_then(|root| root.focus()).filter(|focus| focus.is_ancestor(content));
    if focus.is_some_and(|focus| focus.parent().is_some_and(|entry| entry.has_css_class(UNSAVED))) {
        return;
    }
    clear(content);
    let page = column(16.0);
    page.append(&label("Settings", &["title"]));
    // The sizes balance both columns: the look on the left, everything else on the right.
    let parts = [
        (9, look_section(app)),
        (4, window_section(app)),
        (4, configuration_section(app)),
        (2, updates_section(app)),
        (1, jobs_section(app)),
    ];
    page.append(&columns(parts.map(|(size, part)| (size, part.upcast())).into()));
    let about = line(16.0);
    about.append(&label(&format!("{TITLE} {}", env!("CARGO_PKG_VERSION")), &["caption"]));
    let file = label(&paths::display(&Settings::path()), &["caption", "mono"]);
    file.set_selectable(true);
    about.append(&file);
    page.append(&about);
    if super::wide() {
        content.append(&page);
    } else {
        content.append(&at_most(&page, WIDEST));
    }
}

/// GTK only knows the least size of a widget. This one never scrolls, but it does know the largest.
fn at_most(child: &gtk::Box, width: f32) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .child(child)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_width(true)
        .max_content_width(px(width))
        .halign(gtk::Align::Center)
        .build()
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

/// Buttons in a row, each of which changes a setting to its value.
fn options<T: Copy + PartialEq + 'static>(
    app: &Rc<App>,
    list: &'static [(&'static str, T)],
    current: T,
    set: fn(&mut Settings, T),
) -> gtk::Box {
    let names: Vec<&str> = list.iter().map(|(name, _)| *name).collect();
    let chosen = list.iter().position(|(_, value)| *value == current).unwrap_or(0);
    let changing = Rc::clone(app);
    segments(&names, chosen, move |index| changing.change(|settings| set(settings, list[index].1)))
}

/// Pictures to choose from, side by side, with their names below.
fn samples<T: Copy + PartialEq + 'static>(
    app: &Rc<App>,
    list: Vec<(&'static str, T, gtk::Widget)>,
    current: T,
    set: fn(&mut Settings, T),
) -> gtk::Box {
    let row = line(10.0);
    row.set_homogeneous(true);
    let mut first: Option<gtk::ToggleButton> = None;
    for (name, value, picture) in list {
        let content = column(8.0);
        picture.set_hexpand(true);
        content.append(&picture);
        let words = label(name, &["caption"]);
        words.set_xalign(0.5);
        content.append(&words);
        let button = gtk::ToggleButton::builder()
            .child(&content)
            .css_classes(["sample"])
            .active(value == current)
            .build();
        button.set_group(first.as_ref());
        describe(&button, name);
        button.set_has_tooltip(false);
        let changing = Rc::clone(app);
        button.connect_toggled(move |button| {
            if button.is_active() {
                changing.change(|settings| set(settings, value));
            }
        });
        first.get_or_insert_with(|| button.clone());
        row.append(&button);
    }
    row
}

fn look_section(app: &Rc<App>) -> gtk::Box {
    let page = column(0.0);
    let section = Section::new(&page, "Look");
    let ui = app.settings.borrow().ui.clone();

    let emblems = [
        ("Letters", Emblem::Letters),
        ("Pixels", Emblem::Pixels),
        ("Triangles", Emblem::Triangles),
        ("Plain", Emblem::Plain),
    ];
    let logos = emblems.map(|(name, emblem)| {
        let logo = Logo::sample(emblem);
        logo.set_size_request(-1, px(if super::narrow() { 72.0 } else { 104.0 }));
        (name, emblem, logo.upcast())
    });
    let logos = samples(app, logos.into(), ui.logo, |settings, logo| settings.ui.logo = logo);
    let styles = [("Console", Style::Console), ("Open", Style::Open)];
    let styles = styles.map(|(name, style)| (name, style, drawings::style(style).upcast()));
    let styles = samples(app, styles.into(), ui.style, |settings, style| settings.ui.style = style);
    for (name, pictures) in [("Style", styles), ("Logo", logos)] {
        let choice = column(8.0);
        choice.append(&label(name, &[]));
        choice.append(&pictures);
        section.add(&choice);
    }

    let source = app.theme.borrow().source;
    let words = match source {
        Source::BuiltIn if !theme::has_noctalia() => "Automatic follows the desktop",
        _ => "Automatic follows Noctalia",
    };
    let list = &[("Automatic", Appearance::Auto), ("Dark", Appearance::Dark), ("Light", Appearance::Light)];
    let colors = options(app, list, ui.appearance, |settings, value| settings.ui.appearance = value);
    section.add(&setting("Colors", words, &colors));

    let list = &[
        ("Automatic", Corners::Auto),
        ("Square", Corners::Square),
        ("Round", Corners::Rounded),
        ("Extra", Corners::Extra),
    ];
    let corners = options(app, list, ui.corners, |settings, value| settings.ui.corners = value);
    section.add(&setting("Corners", "", &corners));

    let (sizes, chosen) = with_current(&[0, 80, 90, 100, 110, 125, 150, 175, 200], ui.scale);
    let names: Vec<String> =
        sizes.iter().map(|size| if *size == 0 { "Automatic".into() } else { format!("{size}%") }).collect();
    let sizing = Rc::clone(app);
    let scale = choice(&names.iter().map(String::as_str).collect::<Vec<_>>(), chosen, move |index| {
        sizing.change(|settings| settings.ui.scale = sizes[index]);
    });
    section.add(&setting("Size of text and controls", "Automatic follows the height of the monitor", &scale));

    if theme::has_noctalia() && source != Source::Template {
        let connecting = Rc::clone(app);
        let connect = text_button("Connect", &[], move || match theme::connect() {
            Ok(()) => connecting.tell("Connected. Noctalia now sends its colors", false),
            Err(error) => connecting.tell(format!("{error:#}"), true),
        });
        let words = format!(
            "Puts {NAME}.toml and a template into {}. New colors then arrive at once",
            paths::display(&theme::noctalia_dir())
        );
        section.add(&setting("Colors from Noctalia", &words, &connect));
    }
    page
}

fn window_section(app: &Rc<App>) -> gtk::Box {
    let page = column(0.0);
    let section = Section::new(&page, "Window");
    let ui = app.settings.borrow().ui.clone();
    let floats = gtk4_layer_shell::is_supported();
    if floats {
        let forms = [
            ("Floating", WindowMode::Overlay),
            ("Window", WindowMode::Window),
            ("Side panel", WindowMode::Panel),
        ];
        let forms = forms.map(|(name, form)| (name, form, drawings::form(form, ui.side).upcast()));
        section.add(&samples(app, forms.into(), ui.window, |settings, form| settings.ui.window = form));
    }
    if ui.window != WindowMode::Panel || !floats {
        let list = &[("Small", Size::Small), ("Medium", Size::Medium), ("Large", Size::Large)];
        let size = options(app, list, ui.size, |settings, size| settings.ui.size = size);
        section.add(&setting("Size of the window", "", &size));
    }
    if floats {
        let list = &[("Left", Side::Left), ("Right", Side::Right)];
        let side = options(app, list, ui.side, |settings, side| settings.ui.side = side);
        let words = format!("“{NAME} panel” opens the side panel, whatever is chosen above");
        section.add(&setting("Side of the panel", &words, &side));
    } else {
        let words =
            "Floating windows and the side panel need a desktop with layer shell, which this one lacks";
        section.add(&paragraph(words, &["caption", "setting"]));
    }
    page
}

/// A field that saves with Enter, and says so as soon as there is something to save.
fn field(
    app: &Rc<App>,
    title: &str,
    words: &str,
    (text, found): (&str, &str),
    set: fn(&mut Settings, String),
) -> gtk::Box {
    let entry = gtk::Entry::builder().text(text).placeholder_text(found).width_request(px(230.0)).build();
    let row = setting(title, words, &entry);
    let description = row.first_child().and_then(|words| words.last_child()).and_downcast::<gtk::Label>();
    let (saved, words) = (text.to_string(), words.to_string());
    entry.connect_changed(move |entry| {
        let is_saved = entry.text().trim() == saved;
        let Some(description) = &description else { return };
        if is_saved {
            entry.remove_css_class(UNSAVED);
            description.remove_css_class("accent");
            description.set_label(&words);
        } else {
            entry.add_css_class(UNSAVED);
            description.add_css_class("accent");
            description.set_label("Press Enter to save");
        }
    });
    let changing = Rc::clone(app);
    // Only when somebody is done, because half a path is no path.
    entry.connect_activate(move |entry| {
        if !entry.has_css_class(UNSAVED) {
            return;
        }
        entry.remove_css_class(UNSAVED);
        let text = entry.text().trim().to_string();
        changing.change(|settings| set(settings, text));
        changing.preview.replace(None);
        changing.load(false);
    });
    row
}

fn configuration_section(app: &Rc<App>) -> gtk::Box {
    let page = column(0.0);
    let section = Section::new(&page, "Configuration");
    let settings = app.settings.borrow().clone();
    let (is_loaded, place) = {
        let data = app.data.borrow();
        (data.is_loaded, data.place.clone())
    };
    let folder = place.as_ref().map(|place| paths::display(&place.folder)).unwrap_or_default();
    let host = place.as_ref().map(|place| place.host.clone()).unwrap_or_default();
    let words = if is_loaded && place.is_none() {
        "There is no flake.nix here. Write down where yours is"
    } else {
        "Where flake.nix is. Empty means the usual places"
    };
    let texts = (settings.configuration.folder.as_str(), folder.as_str());
    section.add(&field(app, "Folder", words, texts, |settings, text| settings.configuration.folder = text));
    let texts = (settings.configuration.host.as_str(), host.as_str());
    let words = "Its name in nixosConfigurations";
    section.add(&field(app, "Computer", words, texts, |settings, text| settings.configuration.host = text));
    let standard = Programs::default().source;
    let texts = (settings.programs.source.as_str(), standard.as_str());
    let words = "The channel of Nixpkgs behind the page Programs";
    section.add(&field(app, "Source of new programs", words, texts, |settings, text| {
        settings.programs.source = if text.is_empty() { Programs::default().source } else { text };
    }));
    page
}

fn updates_section(app: &Rc<App>) -> gtk::Box {
    let page = column(0.0);
    let section = Section::new(&page, "Updates");
    let updates = app.settings.borrow().updates.clone();
    let switch = |name: &str, words: &str, is_on: bool, changed: Box<dyn Fn(bool)>| {
        let switch = toggle(is_on, changed);
        switch.update_property(&[gtk::accessible::Property::Label(name)]);
        section.add(&setting(name, words, &switch));
    };
    let changing = Rc::clone(app);
    switch(
        "Check for updates",
        "When the window opens and the last check is more than an hour old",
        updates.check,
        Box::new(move |is_on| changing.change(|settings| settings.updates.check = is_on)),
    );
    let changing = Rc::clone(app);
    switch(
        "Exact list of packages",
        "Downloads the new sources in the background and evaluates them. Without it the list is an estimate",
        updates.exact,
        Box::new(move |is_on| {
            changing.change(|settings| settings.updates.exact = is_on);
            if !is_on {
                changing.stop_looking_ahead();
            }
            changing.look_ahead();
        }),
    );
    page
}

fn jobs_section(app: &Rc<App>) -> gtk::Box {
    let page = column(0.0);
    let section = Section::new(&page, "Jobs");
    let list = &[("Tidy", Detail::Tidy), ("Detailed", Detail::Detailed)];
    let detail =
        options(app, list, app.settings.borrow().ui.jobs, |settings, value| settings.ui.jobs = value);
    let words = "Detailed adds sizes, what is done, and more about the network";
    section.add(&setting("While a job runs", words, &detail));
    page
}
