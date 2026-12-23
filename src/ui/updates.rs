//! What is new, which part of it to take, and which packages come with that.

use std::rc::Rc;

use gtk::{Align, pango, prelude::*};

use super::{
    App, Page,
    activity::{figure, notice},
    widgets::{
        Section, badge, button, chips, clear, column, empty, icon_button, insert, label, line, paragraph,
        row, spinner, text_button,
    },
    words,
};
use crate::engine::{
    check::State,
    lock::Input,
    preview::Preview,
    store::{Change, Changes, Kind},
    switches::Values,
};

/// How many packages are listed before somebody asks for all of them.
const FIRST: usize = 40;
/// A list that is longer than this would make the window slow, and nobody reads it.
const MOST: usize = 600;

pub fn fill(app: &Rc<App>, content: &gtk::Box) {
    clear(content);
    let data = app.data.borrow();
    let news = data.news();
    let chosen = app.chosen_updates();
    let is_checking = app.busy.checking.get();

    let top = line(12.0);
    let words = column(4.0);
    words.set_hexpand(true);
    let title = match (is_checking, news.len()) {
        (true, _) => "Looking for updates".into(),
        (_, 0) if data.check.time == 0 => "Not checked yet".into(),
        (_, 0) => "Everything is up to date".into(),
        (_, count) => format!("{} new", words::count(count, "source"))
            .replace(" new", if count == 1 { " has news" } else { " have news" }),
    };
    words.append(&paragraph(&title, &["title"]));
    let checked = match data.check.time {
        0 => "Asks every source of your system for its newest version".into(),
        time => format!("Checked {}", words::ago(time)),
    };
    words.append(&paragraph(&checked, &["dim"]));
    top.append(&words);
    if is_checking {
        top.append(&spinner());
    } else {
        let checking = Rc::clone(app);
        top.append(&icon_button("refresh", "Look for updates (Ctrl+R)", move || checking.check()));
    }
    content.append(&top);

    if data.is_loaded && data.place.is_none() {
        no_place(app, content);
        return;
    }
    if data.prepared.is_some() && !app.is_working() {
        let waiting = notice("flake", "A new system is ready", "It is built and waits for you.", false);
        let showing = Rc::clone(app);
        waiting.append(&text_button("Review", &["primary"], move || showing.go(Page::Activity)));
        content.append(&waiting);
    }
    if let Some(problem) = &*app.busy.problem.borrow() {
        let title = format!("This update would not work: {}", problem.title);
        content.append(&notice("alert", &title, &problem.advice, true));
    }
    if !data.unknown_files.is_empty() {
        let files = data.unknown_files.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
        let title = format!("Not in Git yet: {files}");
        content.append(&notice(
            "info",
            &title,
            "Nix does not see these files until they are added to Git.",
            false,
        ));
    }

    let actions = line(8.0);
    if !news.is_empty() {
        let updating = Rc::clone(app);
        let text = if chosen.len() == news.len() { "Update all" } else { "Update selected" };
        let classes: &[&str] = if data.prepared.is_none() { &["primary"] } else { &[] };
        let start = button("download", text, classes, move || {
            updating.prepare(updating.chosen_updates(), Values::new());
        });
        start.set_sensitive(!chosen.is_empty() && !app.is_working());
        actions.append(&start);
    }
    let building = Rc::clone(app);
    let build = button("box", "Build without updates", &[], move || {
        building.prepare(Default::default(), Values::new());
    });
    build.set_tooltip_text(Some("Uses what the configuration says right now, with the sources you have"));
    build.set_sensitive(!app.is_working() && data.place.is_some());
    actions.append(&build);
    content.append(&actions);

    commits(app, content);
    sources(app, content, &news);
    drop(data);
    packages(app, content);
    programs(app, content);
}

fn no_place(app: &Rc<App>, content: &gtk::Box) {
    content.append(&empty(
        "folder",
        "Where is your configuration?",
        "This needs the folder with the flake.nix of your system.",
    ));
    let choosing = Rc::clone(app);
    let choose = button("settings", "Open settings", &["primary"], move || choosing.go(Page::Settings));
    choose.set_halign(Align::Center);
    content.append(&choose);
}

/// New commits of the configuration itself.
fn commits(app: &Rc<App>, content: &gtk::Box) {
    let data = app.data.borrow();
    let Some(remote) = data.remote.as_ref().filter(|remote| !remote.waiting.is_empty()) else { return };
    let section = Section::new(content, "Your configuration");
    let count = words::count(remote.waiting.len(), "new commit");
    let detail = if remote.is_split() {
        "There are also commits that only exist here. Bring both together with Git first".to_string()
    } else {
        format!("On the branch {}. Your own changes stay", remote.branch)
    };
    let head = row("branch", &count, &detail);
    let getting = Rc::clone(app);
    let get = button("download", "Get them", &[], move || getting.pull());
    get.set_sensitive(!remote.is_split() && !app.is_working());
    head.append(&get);
    section.add(&head);
    for commit in remote.waiting.iter().take(5) {
        let line = row("", &commit.title, &format!("{}  ·  {}", commit.author, words::ago(commit.time)));
        line.append(&label(&commit.id, &["caption", "version"]));
        section.add(&line);
    }
    if remote.waiting.len() > 5 {
        section.add(&label(&format!("and {} more", remote.waiting.len() - 5), &["caption"]));
    }
}

fn sources(app: &Rc<App>, content: &gtk::Box, news: &[(String, String)]) {
    let data = app.data.borrow();
    if data.inputs.is_empty() {
        return;
    }
    groups(app, content, news);
    let section = Section::new(content, "Sources");
    let mut inputs: Vec<&Input> = data.inputs.iter().collect();
    // What has news comes first.
    inputs.sort_by_key(|input| !matches!(data.state(input), State::New(_)));
    let (mut quiet, mut rows) = (Vec::new(), Vec::new());
    for input in inputs {
        let state = data.state(input);
        if !matches!(state, State::New(_) | State::Failed(_)) {
            quiet.push((input, state));
            continue;
        }
        rows.push(source_row(app, input, &state));
    }
    // Many of them would push the packages out of sight.
    let is_double = super::wide() && rows.len() > 3;
    for part in rows.chunks(if is_double { 2 } else { 1 }) {
        let both = line(40.0);
        both.set_homogeneous(true);
        part.iter().for_each(|row| both.append(row));
        if is_double && part.len() == 1 {
            both.append(&line(0.0));
        }
        section.add(&both);
    }
    // The rest is one line, because there is nothing to decide.
    if !quiet.is_empty() {
        let is_fixed = |state: &State| *state == State::Fixed;
        let names = |wanted: bool| -> Vec<&str> {
            quiet
                .iter()
                .filter(|(_, state)| is_fixed(state) == wanted)
                .map(|(input, _)| input.name.as_str())
                .collect()
        };
        for (names, title, symbol) in [
            (names(false), if data.check.time == 0 { "Not checked yet" } else { "Up to date" }, "check"),
            (names(true), "Kept at one version by the configuration", "lock"),
        ] {
            if !names.is_empty() {
                section.add(&row(symbol, &names.join(", "), title));
            }
        }
    }
}

fn source_row(app: &Rc<App>, input: &Input, state: &State) -> gtk::Box {
    let name = input.name.clone();
    let from = match input.origin.remote() {
        Some((url, branch)) => {
            let short = url.trim_start_matches("https://").trim_start_matches("github.com/").to_string();
            branch.map_or(short.clone(), |branch| format!("{short}, {branch}"))
        }
        None => String::new(),
    };
    let detail = match state {
        State::Failed(error) => error.clone(),
        _ if input.modified > 0 => format!("{from}  ·  yours is {}", words::age(input.modified)),
        _ => from,
    };
    let is_new = matches!(state, State::New(_));
    let line = row(if is_new { "" } else { "alert" }, &name, &detail);
    if let State::New(revision) = state {
        let check = gtk::CheckButton::builder().valign(Align::Center).build();
        check.set_active(!app.choices.borrow().left_out.contains(&name));
        check.update_property(&[gtk::accessible::Property::Label(&name)]);
        let choosing = Rc::clone(app);
        check.connect_toggled(move |check| {
            let is_chosen = check.is_active();
            {
                let left_out = &mut choosing.choices.borrow_mut().left_out;
                if is_chosen {
                    left_out.remove(&name)
                } else {
                    left_out.insert(name.clone())
                };
            }
            choice_changed(&choosing);
        });
        line.prepend(&check);
        let versions = label(
            &format!("{} → {}", words::short(&input.revision), words::short(revision)),
            &["caption", "version", "wide"],
        );
        line.append(&versions);
        if let Some(page) = input.origin.compare_page(&input.revision, revision) {
            let opening = Rc::clone(app);
            line.append(&icon_button("link", "Show the changes on GitHub", move || opening.open_page(&page)));
        }
    } else {
        line.append(&badge("No answer", "stale"));
    }
    line
}

fn choice_changed(app: &Rc<App>) {
    let app = Rc::clone(app);
    // Later, because the box that was pressed is part of the page that is written anew.
    gtk::glib::idle_add_local_once(move || {
        app.look_ahead();
        app.refresh();
    });
}

/// Sources that belong together, as the configuration says.
fn groups(app: &Rc<App>, content: &gtk::Box, news: &[(String, String)]) {
    let data = app.data.borrow();
    let Some(catalog) =
        data.catalog.as_ref().filter(|catalog| !catalog.update_groups.is_empty() && news.len() > 1)
    else {
        return;
    };
    let new: Vec<&String> = news.iter().map(|(name, _)| name).collect();
    let chosen = app.chosen_updates();
    let mut options: Vec<(String, Vec<String>)> =
        vec![("Everything".into(), new.iter().map(|name| (*name).clone()).collect())];
    for (name, members) in &catalog.update_groups {
        let members: Vec<String> = members.iter().filter(|name| new.contains(name)).cloned().collect();
        if !members.is_empty() {
            options.push((words::sentence(name), members));
        }
    }
    let row = chips(options.len());
    let mut has_active = false;
    for (name, members) in options {
        let is_active = !has_active
            && members.len() == chosen.len()
            && members.iter().all(|name| chosen.contains_key(name));
        has_active |= is_active;
        let chip = gtk::ToggleButton::builder().label(&name).active(is_active).build();
        chip.set_tooltip_text(Some(&members.join(", ")));
        let choosing = Rc::clone(app);
        chip.connect_clicked(move |_| {
            let news = choosing.data.borrow().news();
            choosing.choices.borrow_mut().left_out =
                news.into_iter().map(|(name, _)| name).filter(|name| !members.contains(name)).collect();
            choice_changed(&choosing);
        });
        insert(&row, &chip);
    }
    content.append(&row);
}

fn packages(app: &Rc<App>, content: &gtk::Box) {
    if app.chosen_updates().is_empty() {
        return;
    }
    let preview = app.preview.borrow();
    let Some(preview) = &*preview else {
        let waiting = line(10.0);
        waiting.append(&spinner());
        waiting.append(&label("Finding out which packages change", &["dim"]));
        content.append(&waiting);
        return;
    };
    let head = line(12.0);
    let is_closer = app.is_looking_closer();
    let numbers = line(24.0);
    numbers.set_hexpand(true);
    let count = preview.changes.list.len();
    let about = if preview.exact.is_some() || count == 0 { "" } else { "about " };
    if count > 0 || preview.exact.is_some() {
        numbers.append(&figure(&format!("{about}{count}"), "packages change"));
    }
    if let Some(exact) = &preview.exact {
        if exact.download > 0 {
            numbers.append(&figure(&words::size(exact.download), "to download"));
        }
        if exact.builds > 0 {
            numbers.append(&figure(&exact.builds.to_string(), "to build here"));
        }
    }
    head.append(&numbers);
    if is_closer {
        head.append(&spinner());
        head.append(&label("Working out the exact list", &["caption"]));
    } else if preview.exact.is_none() && app.busy.problem.borrow().is_none() {
        let looking = Rc::clone(app);
        let look = text_button("Work it out exactly", &[], move || {
            looking.look_closer();
            looking.refresh();
        });
        look.set_tooltip_text(Some("Downloads the new sources and asks Nix. Your system stays as it is"));
        head.append(&look);
    }
    content.append(&head);
    if count > 0 {
        changes_section(app, content, title(preview), &preview.changes);
    }
}

fn title(preview: &Preview) -> &'static str {
    if preview.exact.is_some() { "Packages" } else { "Packages, a first guess" }
}

/// A list of packages with their old and new versions.
pub fn changes_section(app: &Rc<App>, content: &gtk::Box, title: &str, changes: &Changes) {
    let visible: Vec<&Change> = changes.list.iter().filter(|change| change.kind != Kind::Rebuilt).collect();
    let limit = if app.choices.borrow().shows_all { MOST } else { FIRST };
    let chosen: Vec<&Change> =
        visible.iter().copied().filter(|change| change.is_chosen).take(limit).collect();
    let rest = visible.iter().copied().filter(|change| !change.is_chosen);
    let parts: Vec<&Change> = rest.take(limit.saturating_sub(chosen.len())).collect();
    for (list, title) in
        [(&chosen, title), (&parts, if chosen.is_empty() { title } else { "Parts of other packages" })]
    {
        if !list.is_empty() {
            let section = Section::new(content, title);
            section.add(&table(list));
        }
    }
    let shown = chosen.len() + parts.len();
    let hidden = visible.len() - shown;
    if hidden > 0 && limit == FIRST {
        let showing = Rc::clone(app);
        let more = button("chevron", &format!("Show {hidden} more"), &["ghost"], move || {
            showing.choices.borrow_mut().shows_all = true;
            showing.refresh();
        });
        more.set_halign(Align::Center);
        content.append(&more);
    }
    let mut rest = Vec::new();
    if hidden > 0 && limit > FIRST {
        rest.push(format!("{hidden} more"));
    }
    let rebuilt = changes.count(Kind::Rebuilt);
    if rebuilt > 0 {
        rest.push(format!("{} built again without a new version", words::count(rebuilt, "package")));
    }
    if changes.settings > 0 {
        rest.push(words::count(changes.settings, "changed settings file"));
    }
    if !rest.is_empty() {
        content.append(&paragraph(&format!("Also: {}", rest.join(", ")), &["caption"]));
    }
}

/// As many columns of packages as there is room for.
pub fn table(list: &[&Change]) -> gtk::Box {
    let whole = super::widgets::sides(40.0);
    let count = match list.len() {
        0..6 => 1,
        _ if super::wide() => 3,
        _ => 2,
    };
    for part in list.chunks(list.len().div_ceil(count).max(1)) {
        let side = column(4.0);
        side.set_valign(Align::Start);
        for change in part {
            side.append(&change_row(change));
        }
        whole.append(&side);
    }
    whole
}

fn change_row(change: &Change) -> gtk::Box {
    let row = line(10.0);
    row.add_css_class("change");
    let name = label(&change.name, &[]);
    name.set_hexpand(true);
    row.append(&name);
    match change.kind {
        Kind::Added => {
            row.append(&versions("", &change.after));
            row.append(&badge("New", "good"));
        }
        Kind::Removed => {
            row.append(&versions(&change.before, ""));
            row.append(&badge("Removed", ""));
        }
        _ => row.append(&versions(&change.before, &change.after)),
    }
    let growth = words::growth(change.growth);
    if !growth.is_empty() {
        row.set_tooltip_text(Some(&format!("{growth} on the disk")));
    }
    row
}

/// "1.4.7 → 1.4.8" with only the 8 in color, because that is what is new.
pub fn versions(before: &str, after: &str) -> gtk::Label {
    let escape = |text: &str| gtk::glib::markup_escape_text(text).to_string();
    let color = super::look().palette.primary;
    let text = match (before, after) {
        (before, "") => format!("<s>{}</s>", escape(before)),
        ("", after) => escape(after),
        _ => {
            let (same, new) = after.split_at(words::first_difference(before, after));
            let (same, new) = (escape(same), escape(new));
            format!("{} → {same}<span foreground=\"{color}\" weight=\"600\">{new}</span>", escape(before))
        }
    };
    let label = label("", &["caption", "version"]);
    label.set_markup(&text);
    label.set_xalign(1.0);
    label.set_ellipsize(pango::EllipsizeMode::Middle);
    label
}

/// Programs that were installed without the configuration have updates of their own.
fn programs(app: &Rc<App>, content: &gtk::Box) {
    let data = app.data.borrow();
    if data.program_news.is_empty() {
        return;
    }
    let section = Section::new(content, "Programs you installed yourself");
    let names: Vec<String> = data.program_news.keys().cloned().collect();
    let text = names.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
    let row = row("box", &format!("{} can be updated", words::count(names.len(), "program")), &text);
    let updating = Rc::clone(app);
    let update = button("download", "Update", &[], move || updating.update_programs(names.clone()));
    update.set_sensitive(!app.is_working());
    row.append(&update);
    section.add(&row);
}
