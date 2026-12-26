//! The module about updates. It says the most important of what there is to know: what the job does, that a new system
//! waits, or what is new in the sources.

use std::{rc::Rc, time::Duration};

use gtk::prelude::*;

use super::{
    super::{
        App, activity,
        drawings::Lamps,
        jobs::Job,
        motion,
        page::Page,
        sheets, spot,
        updates::brings,
        widgets::{column, set_text},
        words,
    },
    Need,
    module::{Headline, Module, at_bottom, data},
};
use crate::{
    config::WindowMode,
    engine::{
        check::State,
        store::{Changes, Kind},
    },
    ui::data::Data,
};

/// How often it asks a job how far it is. More often would only be restless.
const EVERY: Duration = Duration::from_secs(1);

/// What the module says while no job runs.
#[derive(Debug, Default, PartialEq)]
struct Story {
    /// Beside the title: when somebody asked the sources, if the story comes from there.
    aside: String,
    large: String,
    rest: String,
    detail: String,
    foot: String,
}

pub struct News {
    pub module: Module,
    headline: Headline,
    /// The story or the job. Both take the same room, so nothing moves when a job starts.
    states: gtk::Stack,
    detail: gtk::Label,
    foot: gtk::Label,
    job: gtk::Label,
    lamps: Lamps,
    action: gtk::Label,
}

impl News {
    pub fn new(app: &Rc<App>) -> Rc<Self> {
        let opening = Rc::clone(app);
        let module = Module::new("Updates", move || open(&opening));
        let headline = Headline::new();
        let [detail, foot, job, action] = std::array::from_fn(|_| data(""));
        // There can be many names, and the lamps leave room for a second line.
        detail.set_wrap(true);
        detail.set_lines(2);
        let states = gtk::Stack::builder().vhomogeneous(true).hhomogeneous(true).build();
        let lamps = Lamps::new();
        let working = column(6.0);
        working.append(&lamps.area);
        working.append(&action);
        for (name, top, bottom) in
            [("story", &detail, foot.upcast_ref::<gtk::Widget>()), ("job", &job, working.upcast_ref())]
        {
            let state = column(4.0);
            state.append(top);
            at_bottom(bottom);
            state.append(bottom);
            states.add_named(&state, Some(name));
        }
        module.add(&headline.widget);
        module.add(&states);
        let news = Rc::new(Self { module, headline, states, detail, foot, job, lamps, action });
        let (app, own) = (Rc::downgrade(app), Rc::downgrade(&news));
        motion::repeat(&news.module.widget, EVERY, move |_| {
            if let (Some(app), Some(own)) = (app.upgrade(), own.upgrade())
                && let Some(job) = &*app.job.borrow()
            {
                own.follow(job);
            }
        });
        news
    }

    pub fn update(&self, app: &App, first: Option<Need>) {
        self.module.set_marked(matches!(first, Some(Need::Updates | Need::Restart)));
        if let Some(job) = &*app.job.borrow() {
            self.follow(job);
            return;
        }
        let (known, is_checking) = (app.data.borrow(), app.busy.checking.get());
        let story = failure(app).unwrap_or_else(|| story(&known, first, is_checking, &brings(app)));
        self.headline.show(&story.large, &story.rest);
        set_text(&self.detail, &story.detail);
        set_text(&self.foot, &story.foot);
        self.states.set_visible_child_name("story");
        let Story { aside, large, rest, detail, foot } = &story;
        self.module.show(aside, &format!("{large} {rest}, {detail}, {foot}"));
    }

    fn follow(&self, job: &Job) {
        let (part, action) = {
            let state = job.live.lock();
            let action = job.end.borrow().clone().unwrap_or_else(|| activity::sentence(&state));
            (state.progress(), action)
        };
        let percent = format!("{:.0} %", part * 100.0);
        self.headline.show(&percent, "");
        set_text(&self.job, &job.title);
        set_text(&self.action, &action);
        self.lamps.fill(part);
        self.states.set_visible_child_name("job");
        self.module.show("", &format!("{}, {percent}, {action}", job.title));
    }
}

/// Goes to where the story comes from.
fn open(app: &Rc<App>) {
    let is_about_job = app.is_working() || app.data.borrow().waiting().is_some() || failure(app).is_some();
    match () {
        () if is_about_job => app.go(Page::Activity),
        () if Need::first(app) == Some(Need::Restart) => app.ask_restart(),
        () => app.go(Page::Updates),
    }
}

impl App {
    fn ask_restart(self: &Rc<Self>) {
        let app = Rc::clone(self);
        let text = "Everything that is open closes. Save your work first.";
        sheets::confirm(self, "Restart the computer?", text, "Restart", move || app.restart());
    }
}

/// A job that did not work. Beside a sidebar this is said there.
fn failure(app: &App) -> Option<Story> {
    if app.form() != WindowMode::Panel {
        return None;
    }
    let finished = app.finished.borrow();
    let finished = finished.as_ref()?;
    Some(Story {
        large: spot::failed(&finished.task).into(),
        detail: finished.problem.title.clone(),
        foot: words::moment(finished.time),
        ..Story::default()
    })
}

fn story(known: &Data, first: Option<Need>, is_checking: bool, brings: &str) -> Story {
    let say = |large: &str, rest: &str, detail: &str, foot: &str| Story {
        large: large.into(),
        rest: rest.into(),
        detail: detail.into(),
        foot: foot.into(),
        ..Story::default()
    };
    if !known.is_loaded {
        return say("Reading", "", "The state of your system", "");
    }
    if let Some(prepared) = known.waiting() {
        return say("Ready", "to switch", "The new system is built", &what_changes(&prepared.changes));
    }
    if first == Some(Need::Restart) {
        return say("Restart", "to finish", "The new kernel starts with the computer", "Ask to restart");
    }
    // In the same words as on the page about updates.
    let (summary, about) = (known.check.summary(known.watched()), known.about_sources());
    let count = words::count(known.watched().count(), "source");
    let names = |is_wanted: fn(&State) -> bool| {
        let wanted = known.watched().filter(|input| is_wanted(&known.state(input)));
        wanted.map(|input| input.name.as_str()).collect::<Vec<_>>().join(", ")
    };
    let is_new = |state: &State| matches!(state, State::New(_));
    let is_silent = |state: &State| matches!(state, State::Failed(_));
    let some = |rest: &'static str| if summary.current == 0 { "" } else { rest };
    let story = match () {
        () if known.lock_problem.is_some() => {
            say("Unknown", "", &about, "Nobody knows which sources there are")
        }
        () if known.inputs.is_empty() => say("No sources", "", "They come with a configuration", ""),
        () if summary.new > 0 => {
            let (number, rest) = about.split_once(' ').unwrap_or((&about, ""));
            say(number, rest, &names(is_new), brings)
        }
        () if is_checking && known.check.time == 0 => {
            say("Looking", "", &names(|_| true), &format!("Asking {count}"))
        }
        () if summary.silent > 0 => say("No answer", some("from some"), &names(is_silent), &about),
        () if summary.unknown > 0 => say("Not checked", some("completely"), &names(|_| true), &about),
        () => say("Up to date", "", &names(|_| true), &format!("{count}, nothing newer")),
    };
    let aside = match known.check.time {
        0 => String::new(),
        _ if known.inputs.is_empty() => String::new(),
        _ if is_checking => "checking".into(),
        time => words::ago(time),
    };
    Story { aside, ..story }
}

/// "12 packages change, +30 MB"
fn what_changes(changes: &Changes) -> String {
    let count = changes.list.iter().filter(|change| change.kind != Kind::Rebuilt).count();
    if count == 0 {
        return "The same packages, with other settings".into();
    }
    let growth = words::growth(changes.growth);
    let verb = if count == 1 { "changes" } else { "change" };
    let growth = if growth.is_empty() { growth } else { format!(", {growth}") };
    format!("{} {verb}{growth}", words::count(count, "package"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{
        check::Check,
        lock::{Input, Origin},
        prepare::Prepared,
        store::Change,
    };

    fn known(time: i64) -> Data {
        let origin = Origin::from_url("github:NixOS/nixpkgs/nixos-unstable");
        let input = Input { name: "nixpkgs".into(), origin, ..Input::default() };
        Data {
            is_loaded: true,
            inputs: vec![input],
            check: Check { time, ..Check::default() },
            ..Data::default()
        }
    }

    #[test]
    fn nothing_is_said_that_nobody_knows() {
        let headline = |known: &Data, is_checking| {
            let Story { large, rest, .. } = story(known, None, is_checking, "");
            format!("{large} {rest}").trim().to_string()
        };
        assert_eq!(headline(&Data::default(), true), "Reading");
        assert_eq!(headline(&Data { is_loaded: true, ..Data::default() }, false), "No sources");
        assert_eq!(headline(&known(0), false), "Not checked");
        assert_eq!(headline(&known(0), true), "Looking");
        let mut known = known(5);
        let (url, branch) = known.inputs[0].origin.remote().unwrap();
        let key = format!("{url} {}", branch.unwrap());
        known.check.failed.insert(key.clone(), "no network".into());
        assert_eq!(headline(&known, false), "No answer");
        known.check = Check { time: 5, newest: [(key.clone(), "abc".into())].into(), ..Check::default() };
        assert_eq!(headline(&known, false), "1 update");
        // What was known before stays while somebody asks again.
        assert_eq!(headline(&known, true), "1 update");
        assert_eq!(story(&known, None, true, "").aside, "checking");
        // When somebody asked has nothing to do with a restart.
        assert_eq!(story(&known, Some(Need::Restart), true, "").aside, "");
        // A build that changed nothing hides no updates, and a new system comes before them.
        let mut nothing = Prepared::default();
        nothing.is_same = true;
        known.prepared = Some(nothing);
        assert_eq!(headline(&known, false), "1 update");
        known.prepared = Some(Prepared::default());
        assert_eq!(headline(&known, false), "Ready to switch");
        known.prepared = None;
        known.inputs[0].revision = "abc".into();
        assert_eq!(headline(&known, false), "Up to date");
    }

    #[test]
    fn changes_in_one_line() {
        let change = |kind| Change {
            name: "mpv".into(),
            kind,
            before: String::new(),
            after: "2".into(),
            growth: 0,
            is_chosen: true,
        };
        let changes = |kinds: &[Kind], growth| Changes {
            list: kinds.iter().copied().map(change).collect(),
            growth,
            ..Changes::default()
        };
        assert_eq!(what_changes(&changes(&[Kind::Rebuilt], 0)), "The same packages, with other settings");
        assert_eq!(what_changes(&changes(&[Kind::Added, Kind::Rebuilt], 0)), "1 package changes");
        let two = changes(&[Kind::Added, Kind::Updated], 30_000_000);
        assert_eq!(what_changes(&two), "2 packages change, +30.0 MB");
    }
}
