//! The versions of the system on a line: what they are, what they changed, and which of them stay.

use std::{collections::BTreeSet, rc::Rc, time::Duration};

use gtk::{Align, glib, prelude::*};

use super::{
    App,
    bar::{Action, Bar},
    diff, drawings,
    page::{Page, What},
    rail::{Line, Paint, Shape, rail},
    sheets,
    widgets::{
        Section, badge, button, chips, clear, column, describe, empty, icon, icon_button, insert, label,
        line, paragraph, px, spinner,
    },
    words,
};
use crate::engine::{
    generations::{self, Generation, older_than},
    store::{Changes, Kind},
};

/// How far below the upper end of a line its dot is, which is the middle of its first line of text.
const MIDDLE: f32 = 23.0;
/// The same where everything stands in three lines.
const NARROW_MIDDLE: f32 = 33.0;
/// Results come in one by one. The page is not written anew for each of them.
const PAUSE: Duration = Duration::from_millis(250);

/// What a generation changed, seen from the one before.
#[derive(Clone)]
pub enum Difference {
    Known(Changes),
    Gone(String),
}

pub fn fill(app: &Rc<App>, content: &gtk::Box) {
    clear(content);
    app.weigh();
    compare(app);
    let data = app.data.borrow();
    let list = &data.generations;
    let head = column(4.0);
    let title = if list.is_empty() { "Generations".into() } else { words::count(list.len(), "generation") };
    head.append(&paragraph(&title, &["title"]));
    let text = "Every build is kept as a generation, and you can go back to each of them.";
    head.append(&paragraph(text, &["dim"]));
    content.append(&head);
    if list.is_empty() {
        if data.is_loaded {
            content.append(&empty("layers", "There are none", "This does not seem to be NixOS."));
        }
        return;
    }
    let keep = app.settings.borrow().generations.keep;
    let marked = app.choices.borrow().marked.clone();
    // Either those that are marked go, or everything that is too old.
    let leaving = if marked.is_empty() { older_than(list, keep as usize) } else { marked.clone() };
    removing(app, keep, !marked.is_empty(), &leaving);

    let whole = column(0.0);
    if !marked.is_empty() {
        whole.add_css_class("marking");
    }
    for (at, one) in list.iter().enumerate() {
        whole.append(&generation(app, list, at, leaving.contains(&one.number)));
    }
    Section::new(content, "History").add(&whole);
}

/// The bar below the page: what would go, how much that frees, and the button that does it.
fn removing(app: &Rc<App>, keep: u32, is_marked: bool, leaving: &BTreeSet<u32>) {
    let count = leaving.len();
    let title = match (count, is_marked) {
        (0, _) => "Nothing to remove".into(),
        (_, true) => format!("{} marked", words::count(count, "generation")),
        (_, false) => format!("{} can go", words::count(count, "older generation")),
    };
    let detail = match &app.slow.borrow().store {
        _ if count == 0 => format!("The newest {keep} stay, and so does what is in use"),
        Some(store) => match store.freed(&|number| leaving.contains(&number)) {
            ..1_000_000 => "They share almost everything with the others".into(),
            size => format!("Frees {}", words::size(size)),
        },
        None => "Weighing them".into(),
    };
    let clearing = Rc::clone(app);
    let bar = Bar::new(title, detail);
    let bar = if is_marked {
        bar.action(
            Action::new("", "Clear", move || {
                clearing.choices.borrow_mut().marked.clear();
                later(&clearing);
            })
            .quiet(),
        )
    } else {
        bar.with(&stepper(app, keep))
    };
    let numbers: Vec<u32> = leaving.iter().copied().collect();
    let asking = Rc::clone(app);
    let text = if is_marked { format!("Remove {count}") } else { "Remove older".into() };
    let remove = Action::new("delete", text, move || {
        let (deleting, numbers) = (Rc::clone(&asking), numbers.clone());
        let title = format!("Remove {}?", words::count(count, "generation"));
        let text = "There is no way back to what is removed. The running system and the next start stay.";
        sheets::confirm(&asking, &title, text, "Remove", move || deleting.delete(numbers.clone()));
    })
    .ready(count > 0 && !app.is_working());
    app.dock(bar.action(if count > 0 { remove.best() } else { remove }));
}

/// How many of the newest ones stay.
fn stepper(app: &Rc<App>, keep: u32) -> gtk::Box {
    let stepper = line(2.0);
    stepper.set_valign(Align::Center);
    let keeping = label("Keep", &["dim"]);
    keeping.set_ellipsize(gtk::pango::EllipsizeMode::None);
    stepper.append(&keeping);
    let fewer = Rc::clone(app);
    let less = icon_button("minus", "Keep fewer", move || set_keep(&fewer, -1));
    less.set_sensitive(keep > 1);
    stepper.append(&less);
    let number = label(&keep.to_string(), &["figure"]);
    number.set_width_chars(2);
    number.set_xalign(0.5);
    number.set_tooltip_text(Some(&format!("The newest {keep} stay")));
    stepper.append(&number);
    let more = Rc::clone(app);
    stepper.append(&icon_button("plus", "Keep more", move || set_keep(&more, 1)));
    stepper
}

fn set_keep(app: &Rc<App>, step: i32) {
    app.change(|settings| {
        settings.generations.keep = settings.generations.keep.saturating_add_signed(step).clamp(1, 99);
    });
    later(app);
}

/// Later, because what was pressed is part of the page that is written anew.
fn later(app: &Rc<App>) {
    let app = Rc::clone(app);
    glib::idle_add_local_once(move || app.refresh());
}

fn middle() -> f32 {
    if super::narrow() { NARROW_MIDDLE } else { MIDDLE }
}

/// One generation: its piece of the line, and beside it a row that opens.
fn generation(app: &Rc<App>, list: &[Generation], at: usize, is_leaving: bool) -> gtk::Box {
    let one = &list[at];
    let number = one.number;
    let is_open = app.choices.borrow().opened == Some(number);
    let whole = line(4.0);
    whole.add_css_class("moment");
    if is_open {
        whole.add_css_class("opened");
    }
    if is_leaving {
        whole.add_css_class("leaving");
    }
    whole.append(&dot(app, list, at, is_leaving));

    let beside = column(0.0);
    let row = line(8.0);
    row.set_height_request(px(middle() * 2.0));
    let open = gtk::Button::builder().child(&words_of(app, list, at, is_open)).build();
    open.set_css_classes(&["open"]);
    open.set_hexpand(true);
    open.update_property(&[gtk::accessible::Property::Label(&format!("Generation {number}"))]);
    open.update_state(&[gtk::accessible::State::Expanded(Some(is_open))]);
    let opening = Rc::clone(app);
    open.connect_clicked(move |_| {
        let is_open = opening.choices.borrow().opened == Some(number);
        opening.choices.borrow_mut().opened = (!is_open).then_some(number);
        later(&opening);
    });
    row.append(&mark(app, one));
    row.append(&open);
    beside.append(&row);
    if is_open {
        beside.append(&details(app, one, list.get(at + 1)));
    }
    whole.append(&beside);
    whole
}

/// The line above the running system is still to come, and what may go hangs on by a thread.
fn dot(app: &Rc<App>, list: &[Generation], at: usize, is_leaving: bool) -> gtk::DrawingArea {
    let one = &list[at];
    let running = list.iter().position(|one| one.is_running);
    let is_marked = !app.choices.borrow().marked.is_empty();
    let keep = app.settings.borrow().generations.keep as usize;
    let line = |upper: usize| {
        if running.is_some_and(|running| upper < running) {
            Line::Broken(|palette| palette.tertiary)
        } else if !is_marked && upper + 1 >= keep.max(1) {
            Line::Broken(|palette| palette.outline)
        } else {
            Line::Through(|palette| palette.outline.mix(palette.primary, 0.35))
        }
    };
    let shape: (Shape, Paint) = match () {
        () if one.is_running => (Shape::Glowing, |palette| palette.primary),
        () if one.is_next => (Shape::Ring, |palette| palette.tertiary),
        () if is_leaving && is_marked => (Shape::Ring, |palette| palette.error),
        () if is_leaving => (Shape::Ring, |palette| palette.on_surface_variant),
        () if one.is_booted => (Shape::Full, |palette| palette.secondary),
        () => (Shape::Full, |palette| palette.on_surface_variant),
    };
    let above = if at == 0 { Line::Nothing } else { line(at - 1) };
    let below = if at + 1 == list.len() { Line::Nothing } else { line(at) };
    rail(if super::narrow() { 22.0 } else { 32.0 }, middle(), shape, above, below)
}

fn mark(app: &Rc<App>, one: &Generation) -> gtk::Widget {
    let number = one.number;
    if one.is_protected() {
        // Just as wide as a box, so that everything lines up.
        let sign = icon("lock");
        sign.set_opacity(0.4);
        sign.set_size_request(px(18.0), -1);
        describe(&sign, "In use, so it stays");
        return sign.upcast();
    }
    let check = gtk::CheckButton::builder()
        .css_classes(["mark"])
        .valign(Align::Center)
        .width_request(px(18.0))
        .build();
    check.set_active(app.choices.borrow().marked.contains(&number));
    describe(&check, &format!("Mark generation {number}"));
    let marking = Rc::clone(app);
    check.connect_toggled(move |check| {
        {
            let marked = &mut marking.choices.borrow_mut().marked;
            if check.is_active() {
                marked.insert(number)
            } else {
                marked.remove(&number)
            };
        }
        later(&marking);
    });
    check.upcast()
}

/// What is said about a generation in one line, or in several where there is less room.
fn words_of(app: &Rc<App>, list: &[Generation], at: usize, is_open: bool) -> gtk::Box {
    let (is_wide, is_narrow) = (super::wide(), super::narrow());
    let one = &list[at];
    let inside = line(if is_narrow { 8.0 } else { 14.0 });
    let figure = label(&one.number.to_string(), &["figure"]);
    // As wide as the largest number, which is the first one.
    figure.set_width_chars(list[0].number.to_string().len() as i32);
    inside.append(&figure);

    let badges = line(6.0);
    for (is_so, text, kind) in [
        (one.is_running, "Running", "new"),
        (one.is_booted && !one.is_running, "Started with", "mild"),
        (one.is_next && !one.is_running, "Next start", "good"),
    ] {
        if is_so {
            badges.append(&badge(text, kind));
        }
    }
    let date = if is_narrow {
        words::short_date(one.created, badges.first_child().is_none())
    } else {
        words::date(one.created)
    };
    let date = label(&date, &["version"]);
    date.set_tooltip_text(Some(&words::ago(one.created)));
    let system = format!("NixOS {}  ·  Linux {}", words::release(&one.version), one.kernel);
    let system = label(&system, &["caption"]);
    let counts = changed(app, one, list.get(at + 1));
    if is_wide {
        date.set_width_chars(18);
        badges.set_size_request(px(170.0), -1);
        system.set_width_chars(26);
        inside.append(&date);
        inside.append(&badges);
        inside.append(&system);
        inside.append(&amount(app, one.number));
        inside.append(&counts);
        if let Some(size) = own_size(app, one.number) {
            size.set_width_chars(9);
            inside.append(&size);
        }
    } else {
        let words = column(2.0);
        words.set_valign(Align::Center);
        let first = line(8.0);
        first.append(&date);
        first.append(&badges);
        words.append(&first);
        words.append(&system);
        inside.append(&words);
        let last = column(2.0);
        last.set_valign(Align::Center);
        last.append(&counts);
        if is_narrow {
            words.set_hexpand(true);
            counts.set_halign(Align::Start);
            words.append(&last);
            words.set_margin_top(px(6.0));
            words.set_margin_bottom(px(6.0));
        } else {
            words.set_size_request(px(230.0), -1);
            counts.set_halign(Align::End);
            if let Some(size) = own_size(app, one.number) {
                last.append(&size);
            }
            inside.append(&amount(app, one.number));
            inside.append(&last);
        }
    }
    inside.append(&icon(if is_open { "chevron" } else { "next" }));
    inside
}

/// What only this generation needs. There is no such column when all of them share everything.
fn own_size(app: &Rc<App>, number: u32) -> Option<gtk::Label> {
    const LEAST: u64 = 1_000_000;
    let data = app.data.borrow();
    let sizes = &data.usage.generations;
    if sizes.values().all(|(_, alone)| *alone < LEAST) {
        return None;
    }
    let alone = sizes.get(&number).map_or(0, |(_, alone)| *alone);
    let text = if alone < LEAST { String::new() } else { words::size(alone) };
    let size = label(&text, &["mono", "quiet"]);
    size.set_xalign(1.0);
    size.set_tooltip_text(Some("Only this generation needs that much"));
    Some(size)
}

/// How much changed compared to the other generations, as blocks in the colors of what it was.
fn amount(app: &Rc<App>, number: u32) -> gtk::DrawingArea {
    let kinds = [Kind::Added, Kind::Removed, Kind::Updated];
    let known = app.differences.borrow();
    let of = |difference: &Difference| match difference {
        Difference::Known(changes) => kinds.map(|kind| changes.count(kind)),
        Difference::Gone(_) => [0; 3],
    };
    let most = known.values().map(|one| of(one).iter().sum()).max().unwrap_or(0);
    drawings::amounts(known.get(&number).map(of).unwrap_or_default(), most)
}

/// "+2 −4 ~31", or why there is no such thing.
fn changed(app: &Rc<App>, one: &Generation, before: Option<&Generation>) -> gtk::Widget {
    let short = |text: &str, hint: &str| {
        let words = label(text, &["caption"]);
        words.set_tooltip_text(Some(hint));
        words.upcast()
    };
    let Some(before) = before else { return short("The oldest one", "There is nothing to compare it with") };
    match app.differences.borrow().get(&one.number) {
        None => short("Comparing", "Finding out what is different"),
        Some(Difference::Gone(text)) => short("Not known", text),
        Some(Difference::Known(_)) if one.path == before.path => {
            short(&format!("Same as {}", before.number), "Both are exactly the same system")
        }
        Some(Difference::Known(changes)) if changes.list.is_empty() => {
            short("Only settings", "All packages are the same")
        }
        Some(Difference::Known(changes)) => diff::counts(changes, !super::narrow()).upcast(),
    }
}

/// Every generation with the one before: its number and both systems, newest first.
fn pairs(app: &App) -> Vec<(u32, String, String)> {
    let data = app.data.borrow();
    data.generations.windows(2).map(|two| (two[0].number, two[1].path.clone(), two[0].path.clone())).collect()
}

/// Compares every generation with the one before, newest first and one at a time. It stops when the page is left.
pub fn compare(app: &Rc<App>) {
    let all = pairs(app);
    let missing: Vec<_> = {
        let known = app.differences.borrow();
        all.iter().filter(|(number, ..)| !known.contains_key(number)).cloned().collect()
    };
    if missing.is_empty() || app.busy.comparing.replace(true) {
        return;
    }
    let (sender, receiver) = async_channel::unbounded();
    let asked = all.clone();
    std::thread::spawn(move || {
        generations::compare(&missing, &all, |number, result| sender.send_blocking((number, result)).is_ok());
    });
    let app = Rc::clone(app);
    glib::spawn_future_local(async move {
        let pages = [Page::Generations, Page::Updates];
        while let Ok(first) = receiver.recv().await {
            // Some were removed in the meantime, so the rest is compared with others now.
            if pairs(&app) != asked {
                break;
            }
            let found = std::iter::once(first).chain(std::iter::from_fn(|| receiver.try_recv().ok()));
            for (number, result) in found {
                let difference = match result {
                    Ok(changes) => Difference::Known(changes),
                    Err(error) => Difference::Gone(error.to_string()),
                };
                app.differences.borrow_mut().insert(number, difference);
            }
            app.changed_on(&pages, What::DATA);
            if !pages.contains(&app.page.get()) || app.view.borrow().is_none() {
                break;
            }
            glib::timeout_future(PAUSE).await;
        }
        app.busy.comparing.set(false);
        if pairs(&app) != asked {
            app.changed_on(&pages, What::DATA);
        }
    });
}

fn details(app: &Rc<App>, one: &Generation, before: Option<&Generation>) -> gtk::Box {
    let details = column(12.0);
    details.add_css_class("inside");
    let number = one.number;
    if !one.is_running || !one.is_next {
        let actions = chips(2);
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
                let action = if now { "Switch" } else { "Use after restart" };
                sheets::ask(&asking, &title, text, action, move || going.go_to(number, now));
            });
            go.set_sensitive(!app.is_working());
            insert(&actions, &go);
        }
        details.append(&actions);
    }
    let Some(before) = before else {
        let text = "This is the oldest one that is left, so there is nothing to compare it with.";
        details.append(&paragraph(text, &["dim"]));
        return details;
    };
    match app.differences.borrow().get(&number) {
        None => {
            let waiting = line(10.0);
            waiting.append(&spinner());
            waiting.append(&label(&format!("Comparing it with {}", before.number), &["dim"]));
            details.append(&waiting);
        }
        Some(Difference::Gone(text)) => {
            let text = format!("It cannot be compared with {}: {text}", before.number);
            details.append(&paragraph(&text, &["dim"]));
        }
        Some(Difference::Known(_)) if one.path == before.path => {
            details.append(&paragraph(&format!("The same system as {}", before.number), &["dim"]));
        }
        Some(Difference::Known(changes)) => {
            let title = format!("Compared with {}", before.number);
            diff::section(app, &details, &title, changes, if super::wide() { 2 } else { 1 });
        }
    }
    details
}
