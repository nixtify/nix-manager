//! What is new, which part of it to take, and what comes with that.

use std::{collections::BTreeMap, rc::Rc};

use gtk::{Align, glib, prelude::*};

use super::{
    App, Page,
    activity::{figure, notice},
    diff,
    rail::{self, Shape, rail},
    widgets::{
        Section, badge, button, card, chips, choice, clear, column, describe, dock, empty, icon, icon_button,
        insert, label, line, paragraph, px, row, spinner, split, text_button, titled,
    },
    words,
};
use crate::engine::{
    check::{self, State},
    commits,
    explain::Problem,
    lock::Input,
    preview::{Exact, Preview},
    switches::Values,
};

/// How many commits of a source are shown.
const COMMITS: usize = 6;
/// More packages than this to build take long enough to say so.
const MANY_BUILDS: usize = 5;

/// What happened in a source since the revision that is in use.
#[derive(Clone)]
pub enum Way {
    Asking,
    Known(commits::Way),
    Gone(String),
}

pub fn fill(app: &Rc<App>, content: &gtk::Box) {
    clear(content);
    let data = app.data.borrow();
    content.append(&head(app));
    if data.is_loaded && data.place.is_none() {
        no_place(app, content);
        return;
    }
    if let Some(problem) = &*app.busy.problem.borrow() {
        let title = format!("This update would not work: {}", problem.title);
        content.append(&notice("alert", &title, &problem.text(), true));
    }
    if let Some(problem) = &data.lock_problem {
        content.append(&notice("alert", &problem.reason, &problem.advice, true));
    }
    if !data.unknown_files.is_empty() {
        let files = data.unknown_files.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
        let title = format!("Not in Git yet: {files}");
        let text = "Nix does not see these files until they are added to Git.";
        content.append(&notice("info", &title, text, false));
    }
    let has_news = !data.news().is_empty();
    if has_news {
        let (left, right) = (column(16.0), column(16.0));
        commits(app, &left);
        sources(app, &left);
        cost(app, &left);
        programs(app, &left);
        packages(app, &right);
        content.append(&split(&left, &right, 440.0));
    } else {
        commits(app, content);
        sources(app, content);
        programs(app, content);
        latest(app, content);
    }
    actions(app);
}

/// What there is to know at once, and the way to ask again.
fn head(app: &Rc<App>) -> gtk::Box {
    let data = app.data.borrow();
    let is_checking = app.busy.checking.get();
    let title = if is_checking { "Looking for updates".into() } else { data.about_sources() };
    let head = column(4.0);
    head.append(&paragraph(&title, &["title"]));
    let row = line(10.0);
    let checked = match data.check.time {
        _ if is_checking => {
            format!("Asking {} for the newest revision", words::count(data.watched().count(), "source"))
        }
        0 => "Asks every source of your system for its newest revision".into(),
        time => format!("Checked {}", words::ago(time)),
    };
    row.append(&label(&checked, &["dim"]));
    if is_checking {
        row.append(&spinner());
    } else {
        let checking = Rc::clone(app);
        let check = button("refresh", "Check", &["small"], move || checking.check());
        check.set_tooltip_text(Some("Look for updates (Ctrl+R)"));
        row.append(&check);
    }
    head.append(&row);
    head
}

/// The bar below the page: what would happen, and the button that does it.
fn actions(app: &Rc<App>) {
    let data = app.data.borrow();
    if data.place.is_none() {
        return;
    }
    let (chosen, news) = (app.chosen_updates(), data.news());
    let is_waiting = data.prepared.is_some() && !app.is_working();
    let detail = match &*app.preview.borrow() {
        Some(preview) => in_short(preview),
        None => String::new(),
    };
    let words = match chosen.len() {
        _ if is_waiting => dock("A new system is ready", "It is built and waits for you"),
        0 => dock("Your configuration", "Builds what it says now, with the sources you have"),
        count => dock(&format!("{count} of {}", words::count(news.len(), "source")), &detail),
    };
    let controls = line(10.0);
    if chosen.is_empty() {
        let building = Rc::clone(app);
        let build = button("box", "Rebuild", &[], move || {
            building.prepare(BTreeMap::new(), Values::new(), Vec::new())
        });
        build.set_sensitive(!app.is_working());
        controls.append(&build);
    } else {
        let text = match chosen.len() {
            1 => format!("Update {}", chosen.keys().next().map_or("", String::as_str)),
            count if count == news.len() => "Update all".into(),
            count => format!("Update {}", words::count(count, "source")),
        };
        let updating = Rc::clone(app);
        let classes: &[&str] = if is_waiting { &[] } else { &["primary"] };
        let update = button("download", &text, classes, move || {
            updating.prepare(updating.chosen_updates(), Values::new(), Vec::new());
        });
        update.set_sensitive(!app.is_working());
        controls.append(&update);
    }
    if is_waiting {
        let showing = Rc::clone(app);
        controls.append(&text_button("Review", &["primary"], move || showing.go(Page::Activity)));
    }
    show_bar(app, &words, &controls);
}

/// Puts words and buttons into the bar below the page. Without enough room, the buttons go below the words.
pub fn show_bar(app: &App, words: &gtk::Box, controls: &gtk::Box) {
    if super::narrow() && controls.observe_children().n_items() > 1 {
        app.dock(words);
        controls.set_halign(Align::End);
        app.dock(controls);
    } else {
        words.append(controls);
        app.dock(words);
    }
}

/// "about 124 packages, 512 MB"
fn in_short(preview: &Preview) -> String {
    let count = words::count(preview.changes.list.len(), "package");
    match &preview.exact {
        Some(exact) if exact.download > 0 => format!("{count}, {}", words::size(exact.download)),
        Some(_) => count,
        None if preview.changes.list.is_empty() => String::new(),
        None => format!("about {count}"),
    }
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
    section.add(&log(&remote.waiting, remote.waiting.len(), 5));
}

/// Commits as dots on a line, newest first.
fn log(list: &[crate::engine::pull::Commit], count: usize, most: usize) -> gtk::Box {
    let whole = column(0.0);
    let shown = list.len().min(most);
    for (at, commit) in list.iter().take(most).enumerate() {
        let row = line(6.0);
        let above = if at == 0 { rail::Line::Nothing } else { rail::Line::Through(|p| p.outline) };
        let below = if at + 1 == count { rail::Line::Nothing } else { rail::Line::Through(|p| p.outline) };
        let dot: (Shape, rail::Paint) =
            if at == 0 { (Shape::Full, |p| p.primary) } else { (Shape::Small, |p| p.on_surface_variant) };
        row.append(&rail(18.0, 14.0, dot, above, below));
        let title = label(&commit.title, &["commit"]);
        title.set_hexpand(true);
        title.set_height_request(px(28.0));
        title.set_tooltip_text(Some(&format!("{}\n{}, {}", commit.title, commit.author, commit.id)));
        row.append(&title);
        let age = label(&words::since(commit.time), &["caption"]);
        age.set_ellipsize(gtk::pango::EllipsizeMode::None);
        row.append(&age);
        whole.append(&row);
    }
    if count > shown {
        let row = line(6.0);
        let more = rail::Line::Broken(|p| p.outline);
        row.append(&rail(18.0, 24.0, (Shape::Small, |p| p.outline), more, rail::Line::Nothing));
        let text = label(&format!("and {} more", count - shown), &["caption"]);
        text.set_height_request(px(28.0));
        row.append(&text);
        whole.append(&row);
    }
    whole
}

fn sources(app: &Rc<App>, content: &gtk::Box) {
    let data = app.data.borrow();
    if data.inputs.is_empty() {
        return;
    }
    let card = card(0.0);
    let chooser = groups(app);
    content.append(&titled("Sources", chooser.as_ref().map(|chooser| chooser.upcast_ref()), &card));
    let mut inputs: Vec<(&Input, State)> = data.watched().map(|input| (input, data.state(input))).collect();
    // What has news comes first, and what never has any comes last.
    inputs.sort_by_key(|(_, state)| match state {
        State::New(_) => 0,
        State::Failed(_) => 1,
        State::Current | State::Unknown => 2,
        State::Fixed => 3,
    });
    let is_table = super::wide() && data.news().is_empty();
    for (at, (input, state)) in inputs.iter().enumerate() {
        if at > 0 {
            card.append(&super::widgets::separator());
        }
        card.append(&source(app, input, state, is_table));
    }
    let ignored: Vec<&Input> =
        data.inputs.iter().filter(|input| data.ignored.contains(&input.name)).collect();
    if ignored.is_empty() {
        return;
    }
    if !inputs.is_empty() {
        card.append(&super::widgets::separator());
    }
    let row = line(10.0);
    row.add_css_class("line");
    let words = label("Ignored", &["caption"]);
    words.set_ellipsize(gtk::pango::EllipsizeMode::None);
    row.append(&words);
    let names = chips(ignored.len());
    names.set_hexpand(true);
    names.set_valign(Align::Center);
    for input in ignored {
        let (taking, name) = (Rc::clone(app), input.name.clone());
        let back = button("restore", &input.name, &["ghost", "small"], move || ignore(&taking, &name, false));
        back.set_tooltip_text(Some(&format!("Look for updates of {} again", input.name)));
        insert(&names, &back);
    }
    row.append(&names);
    card.append(&row);
}

/// Sources that belong together, as the configuration says.
fn groups(app: &Rc<App>) -> Option<gtk::DropDown> {
    let data = app.data.borrow();
    let news = data.news();
    let catalog = data.catalog.as_ref().filter(|catalog| !catalog.update_groups.is_empty())?;
    if news.len() < 2 {
        return None;
    }
    let new: Vec<String> = news.into_iter().map(|(name, _)| name).collect();
    let chosen = app.chosen_updates();
    let mut options: Vec<(String, Vec<String>)> = vec![("Everything".into(), new.clone())];
    for (name, members) in &catalog.update_groups {
        let members: Vec<String> = members.iter().filter(|name| new.contains(name)).cloned().collect();
        if !members.is_empty() {
            options.push((words::sentence(name), members));
        }
    }
    let is_chosen = |members: &Vec<String>| {
        members.len() == chosen.len() && members.iter().all(|name| chosen.contains_key(name))
    };
    let at = options.iter().position(|(_, members)| is_chosen(members)).unwrap_or_else(|| {
        // Something else was marked by hand.
        options.push((format!("{} of {}", chosen.len(), new.len()), chosen.keys().cloned().collect()));
        options.len() - 1
    });
    let (names, members): (Vec<String>, Vec<Vec<String>>) = options.into_iter().unzip();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let choosing = Rc::clone(app);
    let list = choice(&names, at, move |index| {
        let members = &members[index];
        choosing.choices.borrow_mut().left_out =
            new.iter().filter(|name| !members.contains(name)).cloned().collect();
        choice_changed(&choosing);
    });
    describe(&list, "Which sources to update");
    Some(list)
}

fn choice_changed(app: &Rc<App>) {
    let app = Rc::clone(app);
    // Later, because the box that was pressed is part of the page that is written anew.
    glib::idle_add_local_once(move || {
        app.look_ahead();
        app.refresh();
    });
}

/// From now on, or not any more. Only this program knows about it, the configuration stays as it is.
fn ignore(app: &Rc<App>, name: &str, is_ignored: bool) {
    app.change(|settings| {
        let ignored = &mut settings.updates.ignored;
        ignored.retain(|other| other != name);
        if is_ignored {
            ignored.push(name.to_string());
            ignored.sort();
        }
    });
    app.data.borrow_mut().ignored = app.settings.borrow().updates.ignored.clone();
    app.choices.borrow_mut().source = None;
    let is_unknown = {
        let data = app.data.borrow();
        data.inputs.iter().any(|input| input.name == name && data.state(input) == State::Unknown)
    };
    if !is_ignored && is_unknown {
        // Nobody has asked for it lately.
        let app = Rc::clone(app);
        glib::idle_add_local_once(move || app.check());
    } else {
        choice_changed(app);
    }
}

/// Where a source comes from, in short.
fn from(input: &Input) -> String {
    let Some((url, branch)) = input.origin.remote() else { return "Kept at one revision".into() };
    let short = url.trim_start_matches("https://").trim_start_matches("github.com/");
    branch.map_or(short.to_string(), |branch| format!("{short}, {branch}"))
}

/// One source: a line that opens. In a table everything stands in one line, else in two.
fn source(app: &Rc<App>, input: &Input, state: &State, is_table: bool) -> gtk::Box {
    let whole = column(0.0);
    let name = input.name.clone();
    let is_open = app.choices.borrow().source.as_ref() == Some(&name);
    let row = line(12.0);
    row.add_css_class("line");
    row.append(&mark(app, &name, state));

    let inside = line(12.0);
    let age = if input.modified > 0 { words::age(input.modified) } else { String::new() };
    let age = label(&age, &["caption"]);
    age.set_ellipsize(gtk::pango::EllipsizeMode::None);
    age.set_tooltip_text(Some("The age of the revision that is in use"));
    let title = label(&name, &[]);
    let origin = label(&from(input), &["caption"]);
    origin.set_hexpand(true);
    let version: gtk::Widget = match state {
        State::Failed(_) => badge("No answer", "stale").upcast(),
        State::New(newest) => revisions(&input.revision, newest).upcast(),
        _ => {
            let revision = label(words::short(&input.revision), &["mono", "quiet"]);
            revision.set_ellipsize(gtk::pango::EllipsizeMode::None);
            revision.upcast()
        }
    };
    if is_table {
        title.set_width_chars(22);
        title.set_max_width_chars(22);
        age.set_width_chars(15);
        age.set_xalign(1.0);
        for part in [title.upcast_ref::<gtk::Widget>(), origin.upcast_ref(), &version, age.upcast_ref()] {
            inside.append(part);
        }
    } else {
        // The name and its age, and below them where it comes from and which revisions these are.
        title.set_hexpand(true);
        let words = column(2.0);
        words.set_hexpand(true);
        words.set_valign(Align::Center);
        let is_narrow = super::narrow();
        for (left, right) in [(&title, age.upcast_ref::<gtk::Widget>()), (&origin, &version)] {
            if is_narrow && right == &version {
                break;
            }
            let line = line(10.0);
            line.append(left);
            line.append(right);
            words.append(&line);
        }
        if is_narrow {
            version.set_halign(Align::Start);
            words.append(&origin);
            words.append(&version);
        }
        inside.append(&words);
    }
    inside.append(&icon(if is_open { "chevron" } else { "next" }));
    let open = gtk::Button::builder().child(&inside).css_classes(["open"]).hexpand(true).build();
    open.update_property(&[gtk::accessible::Property::Label(&name)]);
    open.update_state(&[gtk::accessible::State::Expanded(Some(is_open))]);
    let (opening, wanted) = (Rc::clone(app), input.clone());
    let newest = if let State::New(newest) = state { Some(newest.clone()) } else { None };
    open.connect_clicked(move |_| toggle(&opening, &wanted, newest.as_deref()));
    row.append(&open);
    whole.append(&row);
    if is_open {
        whole.append(&details(app, input, state));
    }
    whole
}

/// A box to choose it where there is something to choose, and a sign for how it stands everywhere else.
fn mark(app: &Rc<App>, name: &str, state: &State) -> gtk::Widget {
    let place = gtk::CenterBox::builder().width_request(px(18.0)).valign(Align::Center).build();
    let sign = |symbol: &str, class: &str, text: &str| {
        let sign = icon(symbol);
        sign.add_css_class(class);
        describe(&sign, text);
        sign.upcast()
    };
    let inside: gtk::Widget = match state {
        State::New(_) => {
            let check = gtk::CheckButton::builder().css_classes(["mark"]).valign(Align::Center).build();
            check.set_active(!app.choices.borrow().left_out.contains(name));
            describe(&check, &format!("Update {name}"));
            let (choosing, name) = (Rc::clone(app), name.to_string());
            check.connect_toggled(move |check| {
                {
                    let left_out = &mut choosing.choices.borrow_mut().left_out;
                    if check.is_active() {
                        left_out.remove(&name)
                    } else {
                        left_out.insert(name.clone())
                    };
                }
                choice_changed(&choosing);
            });
            return check.upcast();
        }
        State::Current => sign("check", "good", "Up to date"),
        State::Failed(_) => sign("alert", "bad", "No answer"),
        State::Fixed => sign("lock", "dim", "Kept at one revision by the configuration"),
        State::Unknown => sign("clock", "dim", "Not checked yet"),
    };
    place.set_center_widget(Some(&inside));
    place.upcast()
}

/// "23bf328 → 9ac12ef"
fn revisions(old: &str, new: &str) -> gtk::Box {
    let both = line(6.0);
    for (text, class) in [(words::short(old), "quiet"), ("→", "quiet"), (words::short(new), "accent")] {
        let part = label(text, &["mono", class]);
        part.set_ellipsize(gtk::pango::EllipsizeMode::None);
        both.append(&part);
    }
    both
}

fn toggle(app: &Rc<App>, input: &Input, newest: Option<&str>) {
    let is_open = app.choices.borrow().source.as_ref() == Some(&input.name);
    app.choices.borrow_mut().source = (!is_open).then(|| input.name.clone());
    if let Some(newest) = newest.filter(|_| !is_open) {
        ask(app, input, newest);
    }
    let app = Rc::clone(app);
    glib::idle_add_local_once(move || app.refresh());
}

/// Asks what happened in a source, unless that is known or on its way.
fn ask(app: &Rc<App>, input: &Input, newest: &str) {
    let key = (input.name.clone(), newest.to_string());
    if matches!(app.ways.borrow().get(&key), Some(Way::Asking | Way::Known(_))) {
        return;
    }
    app.ways.borrow_mut().insert(key.clone(), Way::Asking);
    let (origin, old, new) = (input.origin.clone(), input.revision.clone(), newest.to_string());
    let app = Rc::clone(app);
    super::widgets::background(
        move || commits::Way::find(&origin, &old, &new),
        move |result| {
            let way = match result {
                Ok(way) => Way::Known(way),
                Err(error) => Way::Gone(error.to_string()),
            };
            app.ways.borrow_mut().insert(key, way);
            app.refresh_if(&[Page::Updates]);
        },
    );
}

/// What is new in a source, and what can be done with it alone.
fn details(app: &Rc<App>, input: &Input, state: &State) -> gtk::Box {
    let details = column(10.0);
    details.add_css_class("inside");
    details.set_margin_start(px(30.0));
    let page = match state {
        State::New(newest) => input.origin.compare_page(&input.revision, newest),
        _ => input.origin.github().map(|(owner, repo)| format!("https://github.com/{owner}/{repo}")),
    };
    let head = line(8.0);
    let mut list = None;
    let title = match state {
        State::New(newest) => {
            let key = (input.name.clone(), newest.clone());
            match app.ways.borrow().get(&key) {
                Some(Way::Known(way)) => {
                    if !way.newest.is_empty() {
                        list = Some(log(&way.newest, way.count, COMMITS));
                    }
                    match way.count {
                        // Somebody has thrown commits away, or the branch is another one now.
                        0 => "It went back to an older revision".into(),
                        count => format!("{} since yours", words::count(count, "commit")),
                    }
                }
                Some(Way::Gone(text)) => text.clone(),
                Some(Way::Asking) | None => {
                    head.append(&spinner());
                    "Asking GitHub what is new".into()
                }
            }
        }
        State::Failed(said) => {
            let problem = check::reason(&input.name, said);
            format!("{}. {}", problem.title, problem.text())
        }
        State::Current if input.modified > 0 => {
            format!("Nothing is newer. This revision is from {}", words::date(input.modified))
        }
        State::Current => "Nothing is newer".into(),
        State::Fixed => "The configuration names one revision, so there is nothing to look for".into(),
        State::Unknown => "Nobody has asked for something newer yet".into(),
    };
    let title = paragraph(&title, &["dim"]);
    title.set_hexpand(true);
    title.set_valign(Align::Center);
    head.append(&title);
    if let Some(page) = page {
        let opening = Rc::clone(app);
        let words = if matches!(state, State::New(_)) { "All of them on GitHub" } else { "Open on GitHub" };
        head.append(&icon_button("link", words, move || opening.open_page(&page)));
    }
    details.append(&head);
    if let Some(list) = list {
        details.append(&list);
    }
    if *state == State::Fixed {
        return details;
    }
    let actions = line(8.0);
    if let State::New(newest) = state {
        let (updating, only) = (Rc::clone(app), BTreeMap::from([(input.name.clone(), newest.clone())]));
        let update = button("download", "Update only this", &[], move || {
            updating.prepare(only.clone(), Values::new(), Vec::new());
        });
        update.set_sensitive(!app.is_working());
        actions.append(&update);
    }
    let (ignoring, name) = (Rc::clone(app), input.name.clone());
    let stop = text_button("Ignore", &["ghost"], move || ignore(&ignoring, &name, true));
    stop.set_tooltip_text(Some("Never look for updates of this source, until you take it back"));
    actions.append(&stop);
    details.append(&actions);
    details
}

/// How much there is to get and to do. The guess knows only a part of it.
fn cost(app: &Rc<App>, content: &gtk::Box) {
    if app.chosen_updates().is_empty() {
        return;
    }
    let preview = app.preview.borrow();
    let section = Section::new(content, "What it takes");
    let is_closer = app.is_looking_closer();
    let Some(preview) = &*preview else {
        section.add(&waiting("Finding out which packages change"));
        return;
    };
    let count = preview.changes.list.len();
    if let Some(exact) = &preview.exact {
        section.add(&numbers(count, exact));
        if !exact.built_here.is_empty() {
            section.add(&builds(&exact.built_here));
        } else if exact.download == 0 {
            section.add(&paragraph("All of it is on this computer already.", &["caption"]));
        }
        return;
    }
    if count > 0 {
        section.add(&figure(&format!("about {count}"), "packages change"));
    }
    if is_closer {
        section.add(&waiting("Nix works out the exact list and the size of the download"));
    } else if app.busy.problem.borrow().is_none() {
        let row = column(8.0);
        let text = if count > 0 {
            "This is a guess from the list of packages. Nix can tell the exact ones, the download and what has to be built."
        } else {
            "Only Nix can tell which packages this changes."
        };
        row.append(&paragraph(text, &["caption"]));
        let looking = Rc::clone(app);
        let look = button("search", "Work it out exactly", &[], move || {
            looking.look_closer();
            looking.refresh();
        });
        look.set_halign(Align::Start);
        look.set_tooltip_text(Some("Downloads the new sources and asks Nix. Your system stays as it is"));
        row.append(&look);
        section.add(&row);
    }
}

fn waiting(text: &str) -> gtk::Box {
    let row = line(10.0);
    row.add_css_class("line");
    row.append(&spinner());
    let words = paragraph(text, &["dim"]);
    words.set_valign(Align::Center);
    row.append(&words);
    row
}

fn numbers(count: usize, exact: &Exact) -> gtk::Grid {
    let grid =
        gtk::Grid::builder().column_homogeneous(true).column_spacing(px(12.0)).row_spacing(px(12.0)).build();
    let builds = exact.built_here.len();
    let mut figures =
        vec![(count.to_string(), if count == 1 { "package changes" } else { "packages change" })];
    if exact.download > 0 {
        figures.push((words::size(exact.download), "to download"));
        figures.push((words::size(exact.unpacked), "unpacked"));
    }
    if builds > 0 {
        figures
            .push((builds.to_string(), if builds == 1 { "package to build" } else { "packages to build" }));
    }
    for (at, (number, name)) in figures.iter().enumerate() {
        grid.attach(&figure(number, name), at as i32 % 2, at as i32 / 2, 1, 1);
    }
    grid
}

/// What no server has. A few of them are quick, many of them are not.
fn builds(names: &[String]) -> gtk::Box {
    let shown = names.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
    let list = match names.len().saturating_sub(4) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    };
    let row = line(10.0);
    row.set_tooltip_text(Some(&names.join(", ")));
    let is_much = names.len() >= MANY_BUILDS;
    let sign = icon(if is_much { "alert" } else { "cpu" });
    sign.set_valign(Align::Start);
    sign.add_css_class(if is_much { "accent" } else { "dim" });
    row.append(&sign);
    let words = column(2.0);
    let title = if is_much {
        "Your computer builds these, which can take long"
    } else {
        "Your computer builds these"
    };
    words.append(&paragraph(title, &[]));
    words.append(&paragraph(&list, &["caption"]));
    row.append(&words);
    row
}

fn packages(app: &Rc<App>, content: &gtk::Box) {
    if app.chosen_updates().is_empty() {
        content.append(&empty("box", "No source is chosen", "Choose one to see which packages it changes."));
        return;
    }
    let preview = app.preview.borrow();
    let Some(preview) = &*preview else { return };
    if preview.changes.list.is_empty() {
        let trouble = preview.trouble.as_ref().map(Problem::text);
        let (title, text) = if preview.exact.is_some() {
            (
                "No package gets a new version",
                "The update only changes settings, or packages are built again.",
            )
        } else {
            (
                "The packages are not known yet",
                trouble.as_deref().unwrap_or("There is no list of packages for these sources to guess from."),
            )
        };
        content.append(&empty("box", title, text));
        return;
    }
    diff::section(app, content, "Packages", &preview.changes, if super::wide() { 2 } else { 1 });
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

/// Without news there is room for what came last.
fn latest(app: &Rc<App>, content: &gtk::Box) {
    super::generations::compare(app);
    let data = app.data.borrow();
    let Some(running) = data.running() else { return };
    let differences = app.differences.borrow();
    if let Some(super::generations::Difference::Known(changes)) = differences.get(&running.number)
        && !changes.list.is_empty()
    {
        let title = format!("What generation {} brought", running.number);
        diff::section(app, content, &title, changes, if super::wide() { 2 } else { 1 });
    }
}
