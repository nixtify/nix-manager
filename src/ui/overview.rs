//! How the system is doing, in one look.

use std::rc::Rc;

use gtk::{Align, prelude::*};

use super::{
    App, Page,
    activity::restart_button,
    drawings, updates,
    widgets::{
        Section, button, card, clear, column, icon, label, line, paragraph, px, row, sides, text_button,
    },
    words,
};
use crate::{
    engine::{store::Kind, switches::Values},
    paths,
};

pub fn fill(app: &Rc<App>, content: &gtk::Box) {
    clear(content);
    if !app.data.borrow().is_loaded {
        return;
    }
    hero(app, content);
    tiles(app, content);
    news(app, content);
    history(app, content);
    configuration(app, content);
}

/// The one thing that matters most right now, with the button for it.
fn hero(app: &Rc<App>, content: &gtk::Box) {
    let data = app.data.borrow();
    let hero = card(16.0);
    hero.add_css_class("hero");
    let top = line(20.0);
    let running = data.running();
    let words = column(4.0);
    words.set_hexpand(true);
    words.set_valign(Align::Center);

    let news = data.news().len();
    let count = app.preview.borrow().as_ref().map_or(0, |preview| preview.changes.list.len());
    let is_checking = app.busy.checking.get();
    let act = |symbol: &str, text: &str, page: Page| {
        let going = Rc::clone(app);
        button(symbol, text, &["primary"], move || going.go(page))
    };
    let actions = line(8.0);
    let (title, detail) = if app.is_working() {
        actions.append(&act("flake", "Show", Page::Activity));
        ("Working on it".to_string(), "You can close the window. It goes on without it.".to_string())
    } else if data.prepared.is_some() {
        actions.append(&act("compare", "Review", Page::Activity));
        ("A new system is ready".into(), "It is built. Have a look at what changes, then switch.".into())
    } else if data.needs_restart {
        let restart = restart_button(app);
        restart.add_css_class("primary");
        actions.append(&restart);
        (
            "Restart when it suits you".into(),
            "A part of the last update only starts with the computer.".into(),
        )
    } else if news > 0 {
        actions.append(&act("download", "See updates", Page::Updates));
        let detail = match count {
            0 => format!("{} of your system moved on.", words::count(news, "source")),
            _ => format!("{} can be newer.", words::count(count, "package")),
        };
        ("Updates are here".into(), detail)
    } else if is_checking {
        ("Looking for updates".into(), "This only takes a moment.".into())
    } else if data.check.time == 0 {
        ("Hello".into(), "Look for updates to see what is new.".into())
    } else {
        ("Everything is up to date".into(), format!("Checked {}.", words::ago(data.check.time)))
    };
    words.append(&paragraph(&title, &["title"]));
    words.append(&paragraph(&detail, &["dim"]));
    top.append(&words);

    if let Some(running) = running {
        let number = column(0.0);
        number.set_valign(Align::Center);
        let figure = label(&running.number.to_string(), &["number", "accent"]);
        let name = label("Generation", &["caption"]);
        for label in [&figure, &name] {
            label.set_xalign(1.0);
            number.append(label);
        }
        top.append(&number);
    }
    hero.append(&top);
    if !is_checking && !app.is_working() {
        let checking = Rc::clone(app);
        let classes: &[&str] = if actions.first_child().is_none() { &["primary"] } else { &[] };
        actions.append(&button("refresh", "Look for updates", classes, move || checking.check()));
    }
    let building = Rc::clone(app);
    let build = button("box", "Build", &[], move || building.prepare(Default::default(), Values::new()));
    build.set_tooltip_text(Some("Builds what the configuration says, without updates"));
    build.set_sensitive(!app.is_working() && data.place.is_some());
    actions.append(&build);
    hero.append(&actions);
    content.append(&hero);
}

fn tiles(app: &Rc<App>, content: &gtk::Box) {
    let data = app.data.borrow();
    let tiles = sides(12.0);
    let add = |symbol: &str, number: &str, name: &str, page: Page| {
        let inside = line(12.0);
        if super::wide() {
            // Where there is less room, the words need it more.
            inside.append(&icon(symbol));
        }
        let words = column(0.0);
        words.append(&label(number, &["figure"]));
        words.append(&label(name, &["caption"]));
        inside.append(&words);
        let tile = gtk::Button::builder().child(&inside).css_classes(["tile"]).hexpand(true).build();
        let going = Rc::clone(app);
        tile.connect_clicked(move |_| going.go(page));
        tiles.append(&tile);
    };
    if let Some(running) = data.running() {
        let release = words::release(&running.version);
        add("flake", &release, &format!("NixOS, kernel {}", running.kernel), Page::System);
        add("clock", &words::since(running.created), "since the last change", Page::Generations);
    }
    if data.usage.total > 0 {
        let free = data.disk.map(|disk| format!("used by Nix, {} left", words::size(disk.left)));
        add("drive", &words::size(data.usage.total), &free.unwrap_or_default(), Page::Storage);
    } else if let Some(disk) = data.disk {
        add("drive", &words::size(disk.left), "left on the disk", Page::Storage);
    }
    if tiles.first_child().is_some() {
        content.append(&tiles);
    }
}

/// The programs that most people look for in an update.
fn news(app: &Rc<App>, content: &gtk::Box) {
    let preview = app.preview.borrow();
    let Some(preview) = preview.as_ref().filter(|_| app.data.borrow().prepared.is_none()) else { return };
    let is_shown = |change: &&crate::engine::store::Change| change.is_chosen && change.kind != Kind::Rebuilt;
    let all = preview.changes.list.iter().filter(is_shown).count();
    let count = if super::wide() { 12 } else { 8 };
    let first: Vec<_> = preview.changes.list.iter().filter(is_shown).take(count).collect();
    if first.is_empty() {
        return;
    }
    let section = Section::new(content, "What is new");
    section.add(&updates::table(&first));
    if all > first.len() {
        let going = Rc::clone(app);
        let more = text_button(&format!("and {} more", all - first.len()), &["ghost"], move || {
            going.go(Page::Updates)
        });
        more.set_halign(Align::Center);
        section.add(&more);
    }
}

fn history(app: &Rc<App>, content: &gtk::Box) {
    let data = app.data.borrow();
    if data.generations.is_empty() {
        return;
    }
    let section = Section::new(content, "Your generations");
    let both = sides(24.0);
    both.set_homogeneous(false);
    let calendar = drawings::calendar(&data.generations);
    calendar.set_size_request(px(300.0), -1);
    calendar.set_margin_top(px(4.0));
    calendar.set_valign(Align::Start);
    both.append(&calendar);
    let side = column(0.0);
    side.set_hexpand(true);
    for one in data.generations.iter().take(3) {
        let text = match (one.is_running, one.is_next) {
            (true, _) => "Running",
            (_, true) => "Starts next",
            _ => "",
        };
        let line = row("", &format!("Generation {}", one.number), &words::ago(one.created));
        if !text.is_empty() {
            line.append(&super::widgets::badge(text, "mild"));
        }
        side.append(&line);
    }
    both.append(&side);
    section.add(&both);
}

fn configuration(app: &Rc<App>, content: &gtk::Box) {
    let data = app.data.borrow();
    let section = Section::new(content, "Configuration");
    let Some(place) = &data.place else {
        let missing =
            row("folder", "No configuration found", "Choose the folder with your flake.nix in the settings");
        let going = Rc::clone(app);
        missing.append(&text_button("Settings", &[], move || going.go(Page::Settings)));
        section.add(&missing);
        return;
    };
    let mut detail = vec![format!("for {}", place.host)];
    if let Some(remote) = &data.remote {
        if !remote.branch.is_empty() {
            detail.push(format!("branch {}", remote.branch));
        }
        if remote.changed > 0 {
            detail.push(words::count(remote.changed, "changed file"));
        }
        if remote.ahead > 0 {
            detail.push(format!("{} not on the server", words::count(remote.ahead, "commit")));
        }
    }
    let line = row("folder", &paths::display(&place.folder), &detail.join("  ·  "));
    if let Some(remote) = data.remote.as_ref().filter(|remote| !remote.waiting.is_empty()) {
        let going = Rc::clone(app);
        let count = words::count(remote.waiting.len(), "new commit");
        line.append(&text_button(&count, &[], move || going.go(Page::Updates)));
    }
    section.add(&line);
    let pending = data.pending();
    if pending > 0 {
        let title = format!(
            "{} not in use yet",
            words::count(pending, "changed switch").replace("switchs", "switches")
        );
        section.add(&row("switches", &title, "The next build brings it in"));
    }
}
