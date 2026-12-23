//! The versions of the system: what they are, what they changed, and which of them stay.

use std::rc::Rc;

use gtk::{Align, prelude::*};

use super::{
    App, sheets,
    widgets::{
        Section, background, badge, button, clear, column, empty, icon, label, line, paragraph, spinner,
        text_button,
    },
    words,
};
use crate::engine::{
    generations::{Generation, older_than},
    store::{self, Changes},
};

/// What a generation changed, seen from the one before.
#[derive(Clone)]
pub enum Difference {
    Looking,
    Known(Changes),
    Gone(String),
}

pub fn fill(app: &Rc<App>, content: &gtk::Box) {
    clear(content);
    app.weigh();
    let data = app.data.borrow();
    let words = column(4.0);
    words.append(&paragraph("Generations", &["title"]));
    let text = "Every build is kept as a generation, so you can always go back to one that worked.";
    words.append(&paragraph(text, &["dim"]));
    content.append(&words);
    if data.generations.is_empty() {
        if data.is_loaded {
            content.append(&empty("layers", "There are none", "This does not seem to be NixOS."));
        }
        return;
    }
    let keep = app.settings.borrow().generations.keep;
    let old = older_than(&data.generations, keep as usize);
    cleaning(app, content, keep, &old.into_iter().collect::<Vec<_>>());

    let section = Section::new(content, &words::count(data.generations.len(), "generation"));
    for (at, one) in data.generations.iter().enumerate() {
        section.add(&generation(app, one, data.generations.get(at + 1)));
    }
}

/// The part that removes old ones: by number, or those that are marked.
fn cleaning(app: &Rc<App>, content: &gtk::Box, keep: u32, old: &[u32]) {
    let card = super::widgets::card(12.0);
    let marked: Vec<u32> = app.choices.borrow().marked.iter().copied().collect();
    let store = app.slow.borrow().store.clone();
    let frees = |numbers: &[u32]| match &store {
        Some(store) => format!("frees {}", words::size(store.freed(&|number| numbers.contains(&number)))),
        None => String::new(),
    };
    let numbers = if marked.is_empty() { old.to_vec() } else { marked.clone() };
    let row = line(12.0);
    row.add_css_class("setting");
    let words = column(2.0);
    words.set_hexpand(true);
    words.set_valign(Align::Center);
    let title = if marked.is_empty() { "Keep the newest" } else { "Marked" };
    let detail = match (numbers.len(), marked.is_empty()) {
        (0, _) => "There are no older ones to remove".to_string(),
        (count, true) => format!("{} to remove  ·  {}", words::count(count, "older one"), frees(&numbers)),
        (count, false) => format!("{}  ·  {}", words::count(count, "generation"), frees(&numbers)),
    };
    words.append(&paragraph(title, &[]));
    words.append(&paragraph(detail.trim_end_matches([' ', '·']), &["caption"]));
    row.append(&words);

    let controls = line(8.0);
    if marked.is_empty() {
        let less = Rc::clone(app);
        let fewer = super::widgets::icon_button("minus", "Keep fewer", move || set_keep(&less, -1));
        fewer.set_sensitive(keep > 1);
        controls.append(&fewer);
        let number = label(&keep.to_string(), &["figure"]);
        number.set_width_chars(2);
        number.set_xalign(0.5);
        controls.append(&number);
        let more = Rc::clone(app);
        controls.append(&super::widgets::icon_button("plus", "Keep more", move || set_keep(&more, 1)));
    } else {
        let clearing = Rc::clone(app);
        controls.append(&text_button("Clear", &["ghost"], move || {
            clearing.choices.borrow_mut().marked.clear();
            clearing.refresh();
        }));
    }
    let count = numbers.len();
    let asking = Rc::clone(app);
    let text = if marked.is_empty() { "Remove older" } else { "Remove marked" };
    let remove = button("delete", text, if count > 0 { &["primary"] } else { &[] }, move || {
        let (deleting, numbers) = (Rc::clone(&asking), numbers.clone());
        let title = format!("Remove {}?", words::count(count, "generation"));
        let text = "There is no way back to what is removed. The running system and the next start stay.";
        sheets::confirm(&asking, &title, text, "Remove", move || deleting.delete(numbers.clone()));
    });
    remove.set_sensitive(count > 0 && !app.is_working());
    controls.append(&remove);
    controls.set_valign(Align::Center);
    row.append(&controls);
    super::widgets::set_narrow(row.upcast_ref(), super::narrow());
    card.append(&row);
    content.append(&card);
}

fn set_keep(app: &Rc<App>, step: i32) {
    app.change(|settings| {
        settings.generations.keep = settings.generations.keep.saturating_add_signed(step).clamp(1, 99);
    });
    app.refresh();
}

fn generation(app: &Rc<App>, one: &Generation, before: Option<&Generation>) -> gtk::Box {
    let whole = column(0.0);
    let number = one.number;
    let is_open = app.choices.borrow().opened == Some(number);
    let row = line(12.0);
    row.add_css_class("line");

    let check = gtk::CheckButton::builder().valign(Align::Center).build();
    check.set_active(app.choices.borrow().marked.contains(&number));
    check.set_sensitive(!one.is_protected());
    super::widgets::describe(
        &check,
        &if one.is_protected() { "In use, so it stays".into() } else { format!("Mark generation {number}") },
    );
    let marking = Rc::clone(app);
    check.connect_toggled(move |check| {
        let is_marked = check.is_active();
        {
            let marked = &mut marking.choices.borrow_mut().marked;
            if is_marked {
                marked.insert(number)
            } else {
                marked.remove(&number)
            };
        }
        let app = Rc::clone(&marking);
        gtk::glib::idle_add_local_once(move || app.refresh());
    });
    row.append(&check);

    let inside = line(12.0);
    let figure = label(&number.to_string(), &["figure"]);
    figure.set_width_chars(4);
    inside.append(&figure);
    let words = column(2.0);
    words.set_hexpand(true);
    words.append(&label(&words::date(one.created), &[]));
    words.append(&label(
        &format!("NixOS {}  ·  Kernel {}", words::release(&one.version), one.kernel),
        &["caption"],
    ));
    inside.append(&words);
    for (is_so, text, kind) in [
        (one.is_running, "Running", "new"),
        (one.is_booted && !one.is_running, "Started with", "mild"),
        (one.is_next && !one.is_running, "Next start", "good"),
    ] {
        if is_so {
            inside.append(&badge(text, kind));
        }
    }
    let usage = app.data.borrow().usage.generations.get(&number).copied();
    if let Some((_, alone)) = usage.filter(|(_, alone)| *alone > 1_000_000) {
        let size = label(&words::size(alone), &["caption", "version", "wide"]);
        size.set_tooltip_text(Some("Only this generation needs that much"));
        inside.append(&size);
    }
    inside.append(&icon(if is_open { "chevron" } else { "next" }));
    let open = gtk::Button::builder().child(&inside).css_classes(["open"]).hexpand(true).build();
    let (opening, paths) = (Rc::clone(app), (one.path.clone(), before.map(|one| one.path.clone())));
    open.connect_clicked(move |_| toggle(&opening, number, &paths));
    row.append(&open);
    whole.append(&row);
    if is_open {
        whole.append(&details(app, one, before));
    }
    whole
}

fn toggle(app: &Rc<App>, number: u32, (path, before): &(String, Option<String>)) {
    let is_open = app.choices.borrow().opened == Some(number);
    app.choices.borrow_mut().opened = (!is_open).then_some(number);
    let is_known = app.differences.borrow().contains_key(&number);
    if let Some(before) = before.clone().filter(|_| !is_open && !is_known) {
        app.differences.borrow_mut().insert(number, Difference::Looking);
        let (app, path) = (Rc::clone(app), path.clone());
        background(
            move || store::compare(&before, &path),
            move |result| {
                let difference = match result {
                    Ok(changes) => Difference::Known(changes),
                    Err(error) => Difference::Gone(error.to_string()),
                };
                app.differences.borrow_mut().insert(number, difference);
                app.refresh_if(&[super::Page::Generations]);
            },
        );
    }
    let app = Rc::clone(app);
    gtk::glib::idle_add_local_once(move || app.refresh());
}

fn details(app: &Rc<App>, one: &Generation, before: Option<&Generation>) -> gtk::Box {
    let details = column(12.0);
    details.add_css_class("details");
    let number = one.number;
    if !one.is_running || !one.is_next {
        let actions = line(8.0);
        for (now, symbol, text) in
            [(true, "restore", "Switch to this"), (false, "power", "Use after restart")]
        {
            if (now && one.is_running) || (!now && one.is_next) {
                continue;
            }
            let asking = Rc::clone(app);
            let go = button(symbol, text, &[], move || {
                let going = Rc::clone(&asking);
                let title = format!("Go to generation {number}?");
                let text =
                    "Your files stay as they are. The next build starts from your configuration again.";
                sheets::ask(&asking, &title, text, text_for(now), move || going.go_to(number, now));
            });
            go.set_sensitive(!app.is_working());
            actions.append(&go);
        }
        details.append(&actions);
    }
    match (before, app.differences.borrow().get(&number)) {
        (None, _) => {
            details.append(&label("This is the oldest one, so there is nothing to compare it with", &["dim"]))
        }
        (_, None | Some(Difference::Looking)) => {
            let waiting = line(10.0);
            waiting.append(&spinner());
            waiting.append(&label("Comparing", &["dim"]));
            details.append(&waiting);
        }
        (_, Some(Difference::Gone(text))) => details.append(&paragraph(text, &["bad"])),
        (Some(before), Some(Difference::Known(changes))) => {
            if changes.list.is_empty() {
                let text =
                    if changes.settings > 0 { "Only settings changed" } else { "The same as the one before" };
                details.append(&label(text, &["dim"]));
            } else {
                let title = format!("Compared with {}", before.number);
                super::diff::section(app, &details, &title, changes, if super::wide() { 2 } else { 1 });
            }
        }
    }
    details
}

fn text_for(now: bool) -> &'static str {
    if now { "Switch" } else { "Use after restart" }
}
