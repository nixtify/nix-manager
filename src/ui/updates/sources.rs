//! The sources: a row for each, with a box to tick where there is something new, and its details when it is open.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

use gtk::{Align, pango::EllipsizeMode, prelude::*};

use super::{
    super::{
        App,
        activity::notice,
        look,
        page::{Page, What},
        pane::Pane,
        rail::{self, Shape, rail},
        widgets::{
            Slot, Wrap, background, badge, button, column, describe, icon, icon_button, label, leave, line,
            paragraph, px, row, set_class, set_text, spinner, text_button,
        },
        words,
    },
    choice_changed,
};
use crate::engine::{
    check::{self, State},
    commits,
    explain::Problem,
    lock::Input,
    pull::{Commit, Remote},
    switches::Values,
};

/// How many commits of a source are shown.
const COMMITS: usize = 6;
/// How many of the configuration.
const OWN_COMMITS: usize = 5;

/// What happened in a source since the revision that is in use.
#[derive(Clone, Debug, PartialEq)]
pub enum Way {
    Asking,
    Known(commits::Way),
    Gone(Problem),
}

/// Sources that stand together, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    News,
    Silent,
    Unasked,
    Quiet,
}

impl Group {
    const ALL: [Self; 4] = [Self::News, Self::Silent, Self::Unasked, Self::Quiet];

    fn of(state: &State) -> Self {
        match state {
            State::New(_) => Self::News,
            State::Failed(_) => Self::Silent,
            State::Unknown => Self::Unasked,
            State::Current | State::Fixed => Self::Quiet,
        }
    }

    /// The first group needs no name, because it is what the page is about.
    fn name(self) -> &'static str {
        match self {
            Self::News => "",
            Self::Silent => "These did not answer",
            Self::Unasked => "Not checked yet",
            Self::Quiet => "Up to date, nothing to do",
        }
    }
}

pub struct Sources {
    pub pane: Pane,
    app: Rc<App>,
    choice: Choice,
    unknown_files: Slot<Vec<String>>,
    commits: Slot<(Option<Remote>, bool)>,
    /// The name and the rows of every group.
    groups: [(gtk::Label, gtk::Box); 4],
    rows: RefCell<BTreeMap<String, Source>>,
    ignored: Slot<Vec<String>>,
    programs: Slot<(Vec<String>, bool)>,
}

impl Sources {
    pub fn new(app: &Rc<App>) -> Self {
        let (pane, content, choice) = (Pane::new("Sources"), column(0.0), Choice::new(app));
        pane.set_aside(&choice.list);
        let groups = Group::ALL.map(|group| (label(group.name(), &["caption", "group"]), column(0.0)));
        let (unknown_files, commits) = (Slot::new(), Slot::new());
        let (ignored, programs) = (Slot::new(), Slot::new());
        content.append(&unknown_files.place);
        content.append(&commits.place);
        for (name, rows) in &groups {
            content.append(name);
            content.append(rows);
        }
        content.append(&ignored.place);
        content.append(&programs.place);
        pane.set_content(&content);
        let (app, rows) = (Rc::clone(app), RefCell::default());
        Self { pane, app, choice, unknown_files, commits, groups, rows, ignored, programs }
    }

    pub fn update(&self, app: &Rc<App>) {
        let data = app.data.borrow();
        let is_working = app.is_working();
        self.choice.update(app);
        self.unknown_files.show(data.unknown_files.clone(), |place, files| unknown_files(place, files));
        let remote = data.remote.clone().filter(|remote| !remote.waiting.is_empty());
        self.commits.show((remote, is_working), |place, (remote, is_working)| {
            if let Some(remote) = remote {
                own_commits(app, place, remote, *is_working);
            }
        });

        let mut inputs: Vec<(&Input, State)> =
            data.watched().map(|input| (input, data.state(input))).collect();
        inputs.sort_by_key(|(input, state)| (*state == State::Fixed, input.name.clone()));
        let mut rows = self.rows.borrow_mut();
        rows.retain(|name, source| {
            let is_there = inputs.iter().any(|(input, _)| input.name == *name);
            if !is_there {
                leave(&source.whole);
            }
            is_there
        });
        for (group, (name, place)) in Group::ALL.into_iter().zip(&self.groups) {
            let own = || inputs.iter().filter(|(_, state)| Group::of(state) == group);
            name.set_visible(own().next().is_some() && !group.name().is_empty());
            let mut above: Option<gtk::Box> = None;
            for (input, state) in own() {
                let source =
                    rows.entry(input.name.clone()).or_insert_with(|| Source::new(&self.app, &input.name));
                source.update(app, input, state);
                source.put(place, above.as_ref());
                above = Some(source.whole.clone());
            }
        }
        drop(rows);

        let is_ignored = |input: &&Input| data.ignored.contains(&input.name);
        let names = data.inputs.iter().filter(is_ignored).map(|input| input.name.clone()).collect();
        self.ignored.show(names, |place, names| ignored(app, place, names));
        let names = data.program_news.keys().cloned().collect();
        self.programs.show((names, is_working), |place, (names, is_working)| {
            programs(app, place, names, *is_working);
        });
    }
}

/// What can be chosen at once, with the sources that belong to it.
type Options = Vec<(String, Vec<String>)>;

/// A list of all sources with news, and of those that belong together, as the configuration says.
struct Choice {
    list: gtk::DropDown,
    /// Each choice with its sources. Those that somebody ticked by hand come last.
    options: Rc<RefCell<Options>>,
    /// Whether the program itself changes the list right now.
    is_written: Rc<Cell<bool>>,
}

impl Choice {
    fn new(app: &Rc<App>) -> Self {
        let list = gtk::DropDown::from_strings(&[]);
        list.set_valign(Align::Center);
        describe(&list, "Which sources to update");
        let (options, is_written) = (Rc::<RefCell<Options>>::default(), Rc::<Cell<bool>>::default());
        let (app, own, writes) = (Rc::clone(app), Rc::clone(&options), Rc::clone(&is_written));
        list.connect_selected_notify(move |list| {
            let members = own.borrow().get(list.selected() as usize).map(|(_, members)| members.clone());
            let Some(members) = members.filter(|_| !writes.get()) else { return };
            let news = app.data.borrow().news();
            let left_out = news.into_iter().map(|(name, _)| name).filter(|name| !members.contains(name));
            app.choices.borrow_mut().left_out = left_out.collect();
            choice_changed(&app);
        });
        Self { list, options, is_written }
    }

    fn update(&self, app: &App) {
        let data = app.data.borrow();
        let news: Vec<String> = data.news().into_iter().map(|(name, _)| name).collect();
        let groups = data.catalog.as_ref().map(|catalog| &catalog.update_groups);
        let Some(groups) = groups.filter(|groups| !groups.is_empty() && news.len() > 1) else {
            self.list.set_visible(false);
            return;
        };
        let chosen: Vec<String> = app.chosen_updates().into_keys().collect();
        let (options, at) = options(groups, &news, &chosen);
        self.is_written.set(true);
        if *self.options.borrow() != options {
            let names: Vec<&str> = options.iter().map(|(name, _)| name.as_str()).collect();
            self.list.set_model(Some(&gtk::StringList::new(&names)));
        }
        self.options.replace(options);
        self.list.set_selected(at as u32);
        self.is_written.set(false);
        self.list.set_visible(true);
    }
}

/// What there is to choose, and which of that is chosen.
fn options(groups: &BTreeMap<String, Vec<String>>, news: &[String], chosen: &[String]) -> (Options, usize) {
    let mut options = vec![("Everything".to_string(), news.to_vec())];
    for (name, members) in groups {
        let members: Vec<String> = members.iter().filter(|name| news.contains(name)).cloned().collect();
        if !members.is_empty() {
            options.push((words::sentence(name), members));
        }
    }
    let is_chosen = |members: &[String]| {
        members.len() == chosen.len() && members.iter().all(|name| chosen.contains(name))
    };
    let at = options.iter().position(|(_, members)| is_chosen(members)).unwrap_or_else(|| {
        options.push((format!("{} of {}", chosen.len(), news.len()), chosen.to_vec()));
        options.len() - 1
    });
    (options, at)
}

/// What a source has when it is open.
#[derive(Clone, Debug, PartialEq)]
struct Details {
    input: Input,
    state: State,
    way: Option<Way>,
    is_working: bool,
}

/// One source: a line that opens in its place.
struct Source {
    whole: gtk::Box,
    line: gtk::Box,
    check: gtk::CheckButton,
    sign: Slot<(&'static str, &'static str)>,
    age: gtk::Label,
    /// The age, or that the source is being asked.
    ages: gtk::Stack,
    origin: gtk::Label,
    /// The revision in use, an arrow and the new one.
    revisions: [gtk::Label; 3],
    silence: gtk::Label,
    chevron: gtk::DrawingArea,
    open: gtk::Button,
    details: Slot<Details>,
    revealer: gtk::Revealer,
}

impl Source {
    fn new(app: &Rc<App>, name: &str) -> Self {
        let whole = column(0.0);
        whole.add_css_class("source");
        whole.set_widget_name(&format!("source {name}"));
        let line_ = line(12.0);
        line_.add_css_class("line");

        let check = gtk::CheckButton::builder().css_classes(["mark"]).valign(Align::Center).build();
        describe(&check, &format!("Update {name}"));
        let (choosing, own) = (Rc::clone(app), name.to_string());
        check.connect_toggled(move |check| {
            let is_new = {
                let left_out = &mut choosing.choices.borrow_mut().left_out;
                if check.is_active() { left_out.remove(&own) } else { left_out.insert(own.clone()) }
            };
            if is_new {
                choice_changed(&choosing);
            }
        });
        let sign = Slot::new();
        sign.place.set_valign(Align::Center);
        sign.place.set_halign(Align::Center);
        let mark = column(0.0);
        mark.set_width_request(px(18.0));
        mark.set_valign(Align::Center);
        mark.append(&check);
        mark.append(&sign.place);
        line_.append(&mark);

        let whole_label = |classes: &[&str]| {
            let label = label("", classes);
            label.set_ellipsize(EllipsizeMode::None);
            label
        };
        let (title, age) = (label(name, &[]), whole_label(&["caption"]));
        title.set_hexpand(true);
        age.set_xalign(1.0);
        age.set_tooltip_text(Some("The age of the revision that is in use"));
        let asking = spinner();
        asking.set_halign(Align::End);
        let ages = gtk::Stack::new();
        ages.add_named(&age, Some("age"));
        ages.add_named(&asking, Some("asking"));
        let origin = label("", &["caption"]);
        origin.set_hexpand(true);
        let revisions =
            [["mono", "quiet"], ["mono", "quiet"], ["mono", "accent"]].map(|class| whole_label(&class));
        let silence = badge("No answer", "stale");
        let (words, upper, lower, version) = (column(2.0), line(10.0), line(10.0), line(6.0));
        words.set_hexpand(true);
        words.set_valign(Align::Center);
        upper.append(&title);
        upper.append(&ages);
        lower.append(&origin);
        revisions.iter().for_each(|part| version.append(part));
        version.append(&silence);
        lower.append(&version);
        words.append(&upper);
        words.append(&lower);

        let inside = line(12.0);
        let chevron = icon("next");
        chevron.add_css_class("chevron");
        inside.append(&words);
        inside.append(&chevron);
        let open = gtk::Button::builder().child(&inside).css_classes(["open"]).hexpand(true).build();
        open.update_property(&[gtk::accessible::Property::Label(name)]);
        let (opening, own) = (Rc::clone(app), name.to_string());
        open.connect_clicked(move |_| toggle(&opening, &own));
        line_.append(&open);

        let details = Slot::new();
        let revealer = gtk::Revealer::builder()
            .child(&details.place)
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .transition_duration(if look().animations { 160 } else { 0 })
            .build();
        whole.append(&line_);
        whole.append(&revealer);
        Self {
            whole,
            line: line_,
            check,
            sign,
            age,
            ages,
            origin,
            revisions,
            silence,
            chevron,
            open,
            details,
            revealer,
        }
    }

    /// Moves the row only if it stands somewhere else.
    fn put(&self, place: &gtk::Box, above: Option<&gtk::Box>) {
        let above: Option<&gtk::Widget> = above.map(|above| above.upcast_ref());
        if self.whole.parent().as_ref() != Some(place.upcast_ref()) {
            leave(&self.whole);
            place.insert_child_after(&self.whole, above);
        } else if self.whole.prev_sibling().as_ref() != above {
            place.reorder_child_after(&self.whole, above);
        }
    }

    fn update(&self, app: &Rc<App>, input: &Input, state: &State) {
        let newest = if let State::New(newest) = state { Some(newest) } else { None };
        self.check.set_visible(newest.is_some());
        // The box tells its own part of the program when it changes, which then must be able to look at the choices.
        let is_chosen = !app.choices.borrow().left_out.contains(&input.name);
        self.check.set_active(is_chosen);
        self.sign.place.set_visible(newest.is_none());
        let (symbol, class, reason) = sign(state);
        self.sign.show((symbol, class), |place, (symbol, class)| {
            let sign = icon(symbol);
            sign.add_css_class(class);
            place.append(&sign);
        });
        self.line.set_tooltip_text((!reason.is_empty()).then_some(reason));
        set_class(&self.whole, "still", newest.is_none());

        set_text(&self.age, &if input.modified > 0 { words::age(input.modified) } else { String::new() });
        let is_asked = app.busy.checking.get() && *state != State::Fixed;
        self.ages.set_visible_child_name(if is_asked { "asking" } else { "age" });
        set_text(&self.origin, &from(input));
        let is_silent = matches!(state, State::Failed(_));
        let [old, arrow, new] = &self.revisions;
        set_text(old, words::short(&input.revision));
        set_text(arrow, "→");
        set_text(new, newest.map_or("", |newest| words::short(newest)));
        old.set_visible(!is_silent);
        arrow.set_visible(newest.is_some());
        new.set_visible(newest.is_some());
        self.silence.set_visible(is_silent);

        let is_open = app.choices.borrow().source.as_ref() == Some(&input.name);
        if is_open {
            let key = newest.map(|newest| (input.name.clone(), newest.clone()));
            let way = key.and_then(|key| app.ways.borrow().get(&key).cloned());
            let (input, state) = (input.clone(), state.clone());
            let shown = Details { input, state, way, is_working: app.is_working() };
            self.details.show(shown, |place, shown| details(app, place, shown));
        }
        self.revealer.set_reveal_child(is_open);
        set_class(&self.chevron, "down", is_open);
        self.open.update_state(&[gtk::accessible::State::Expanded(Some(is_open))]);
    }
}

/// How a source without news stands, and the reason in words.
fn sign(state: &State) -> (&'static str, &'static str, &'static str) {
    match state {
        State::New(_) => ("", "dim", ""),
        State::Current => ("check", "dim", "Up to date, there is nothing newer"),
        State::Failed(_) => {
            ("alert", "bad", "This source did not answer, so nobody knows whether something is new")
        }
        State::Fixed => ("lock", "dim", "The configuration keeps it at one revision"),
        State::Unknown => ("clock", "dim", "Nobody has asked this source yet"),
    }
}

/// Where a source comes from, in short.
fn from(input: &Input) -> String {
    let Some((url, branch)) = input.origin.remote() else { return "Kept at one revision".into() };
    let short = url.trim_start_matches("https://").trim_start_matches("github.com/");
    branch.map_or(short.to_string(), |branch| format!("{short}, {branch}"))
}

/// Opens a source, or closes it again. Only one is open at a time.
fn toggle(app: &Rc<App>, name: &str) {
    let is_open = app.choices.borrow().source.as_deref() == Some(name);
    app.choices.borrow_mut().source = (!is_open).then(|| name.to_string());
    let wanted = {
        let data = app.data.borrow();
        let input = data.inputs.iter().find(|input| input.name == name && !is_open);
        input.and_then(|input| match data.state(input) {
            State::New(newest) => Some((input.clone(), newest)),
            _ => None,
        })
    };
    if let Some((input, newest)) = wanted {
        ask(app, &input, &newest);
    }
    app.changed_on(&[Page::Updates], What::CHOICE);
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
    background(
        move || commits::Way::find(&origin, &old, &new),
        move |result| {
            let way = match result {
                Ok(way) => Way::Known(way),
                Err(error) => Way::Gone(Problem::of(&error)),
            };
            app.ways.borrow_mut().insert(key, way);
            app.changed_on(&[Page::Updates], What::DATA);
        },
    );
}

/// What is new in a source, and what can be done with it alone.
fn details(app: &Rc<App>, place: &gtk::Box, shown: &Details) {
    let Details { input, state, way, is_working } = shown;
    let details = column(10.0);
    details.add_css_class("inside");
    details.set_margin_start(px(30.0));
    let page = match state {
        State::New(newest) => input.origin.compare_page(&input.revision, newest),
        _ => input.origin.github().map(|(owner, repo)| format!("https://github.com/{owner}/{repo}")),
    };
    let head = line(8.0);
    if *way == Some(Way::Asking) {
        head.append(&spinner());
    }
    let title = paragraph(&story(shown), &["dim"]);
    title.set_hexpand(true);
    title.set_valign(Align::Center);
    head.append(&title);
    if let Some(page) = page {
        let opening = Rc::clone(app);
        let words = if matches!(state, State::New(_)) { "All of them on GitHub" } else { "Open on GitHub" };
        head.append(&icon_button("link", words, move || opening.open_page(&page)));
    }
    details.append(&head);
    if let Some(Way::Known(way)) = way
        && !way.newest.is_empty()
    {
        details.append(&log(&way.newest, way.count, COMMITS));
    }
    place.append(&details);
    if *state == State::Fixed {
        return;
    }
    let actions = line(8.0);
    if let State::New(newest) = state {
        let (updating, only) = (Rc::clone(app), BTreeMap::from([(input.name.clone(), newest.clone())]));
        let update = button("download", "Update only this", &["small"], move || {
            updating.prepare(only.clone(), Values::new(), Vec::new());
        });
        update.set_sensitive(!is_working);
        actions.append(&update);
    }
    let (ignoring, name) = (Rc::clone(app), input.name.clone());
    let stop = text_button("Ignore", &["ghost", "small"], move || ignore(&ignoring, &name, true));
    stop.set_tooltip_text(Some("Never look for updates of this source, until you take it back"));
    actions.append(&stop);
    details.append(&actions);
}

/// What there is to say about an open source, in one sentence.
fn story(shown: &Details) -> String {
    match (&shown.state, &shown.way) {
        // Somebody has thrown commits away, or the branch is another one now.
        (State::New(_), Some(Way::Known(way))) if way.count == 0 => {
            "It went back to an older revision".into()
        }
        (State::New(_), Some(Way::Known(way))) => {
            format!("{} since yours", words::count(way.count, "commit"))
        }
        (State::New(_), Some(Way::Gone(problem))) => said(problem),
        (State::New(_), _) => "Asking GitHub what is new".into(),
        (State::Failed(answer), _) => said(&check::reason(&shown.input.name, answer)),
        (State::Current, _) if shown.input.modified > 0 => {
            format!("Nothing is newer. This revision is from {}", words::date(shown.input.modified))
        }
        (State::Current, _) => "Nothing is newer".into(),
        (State::Fixed, _) => "The configuration names one revision, so there is nothing to look for".into(),
        (State::Unknown, _) => "Nobody has asked for something newer yet".into(),
    }
}

fn said(problem: &Problem) -> String {
    format!("{}. {}", problem.title, problem.text()).trim_end().into()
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
        app.check();
    } else {
        choice_changed(app);
    }
}

fn ignored(app: &Rc<App>, place: &gtk::Box, names: &[String]) {
    if names.is_empty() {
        return;
    }
    place.append(&label("Ignored", &["caption", "group"]));
    let chips = Wrap::new(8.0);
    for name in names {
        let (taking, own) = (Rc::clone(app), name.clone());
        let back = button("restore", name, &["ghost", "small"], move || ignore(&taking, &own, false));
        back.set_tooltip_text(Some(&format!("Look for updates of {name} again")));
        chips.append(&back);
    }
    place.append(&chips);
}

fn unknown_files(place: &gtk::Box, files: &[String]) {
    if files.is_empty() {
        return;
    }
    let first = files.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    let text = "Nix does not see these files until they are added to Git.";
    let notice = notice("info", &format!("Not in Git yet: {first}"), text, false);
    notice.set_margin_bottom(px(8.0));
    place.append(&notice);
}

/// New commits of the configuration itself.
fn own_commits(app: &Rc<App>, place: &gtk::Box, remote: &Remote, is_working: bool) {
    let block = column(4.0);
    block.add_css_class("source");
    let count = format!("{} in your configuration", words::count(remote.waiting.len(), "new commit"));
    let detail = if remote.is_split() {
        "There are also commits that only exist here. Bring both together with Git first".to_string()
    } else {
        format!("On the branch {}. Your own changes stay", remote.branch)
    };
    let head = row("branch", &count, &detail);
    let getting = Rc::clone(app);
    let get = button("download", "Get them", &["small"], move || getting.pull());
    get.set_valign(Align::Center);
    get.set_sensitive(!remote.is_split() && !is_working);
    head.append(&get);
    block.append(&head);
    block.append(&log(&remote.waiting, remote.waiting.len(), OWN_COMMITS));
    place.append(&block);
}

/// Programs that were installed without the configuration have updates of their own.
fn programs(app: &Rc<App>, place: &gtk::Box, names: &[String], is_working: bool) {
    if names.is_empty() {
        return;
    }
    place.append(&label("Programs you installed yourself", &["caption", "group"]));
    let text = names.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
    let row = row("box", &format!("{} can be updated", words::count(names.len(), "program")), &text);
    let (updating, names) = (Rc::clone(app), names.to_vec());
    let update = button("download", "Update", &["small"], move || updating.update_programs(names.clone()));
    update.set_valign(Align::Center);
    update.set_sensitive(!is_working);
    row.append(&update);
    place.append(&row);
}

/// Commits as dots on a line, newest first.
fn log(list: &[Commit], count: usize, most: usize) -> gtk::Box {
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
        age.set_ellipsize(EllipsizeMode::None);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> Vec<String> {
        text.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn groups_of_sources() {
        let groups =
            BTreeMap::from([("desktop".to_string(), names("mango stylix")), ("old".into(), names("gone"))]);
        let news = names("mango nixpkgs stylix");
        let (all, at) = options(&groups, &news, &news);
        let titles: Vec<&str> = all.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!((titles, at), (vec!["Everything", "Desktop"], 0));
        assert_eq!(options(&groups, &news, &names("stylix mango")).1, 1);
        // Something that somebody ticked by hand has its own line.
        let (all, at) = options(&groups, &news, &names("nixpkgs"));
        assert_eq!((all[at].0.as_str(), at), ("1 of 3", 2));
    }

    #[test]
    fn silence_is_not_up_to_date() {
        let failed = State::Failed("No route".into());
        assert_eq!(Group::of(&failed), Group::Silent);
        assert_eq!(Group::of(&State::Unknown), Group::Unasked);
        assert!(sign(&failed).2.contains("did not answer"));
        let input = Input { name: "stylix".into(), ..Input::default() };
        let shown = Details { input, state: failed, way: None, is_working: false };
        assert!(story(&shown).starts_with("stylix did not answer. No route."), "{}", story(&shown));
    }
}
