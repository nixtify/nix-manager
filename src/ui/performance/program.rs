//! The program that the page is about: the one that works most right now, or the one that somebody has chosen. What it
//! is, since when it runs, and what it needs.

use std::rc::Rc;

use gtk::{Align, pango, prelude::*};

use super::{
    blocks::{Meter, Shares},
    columns::{Columns, Scale, round_up},
    order::traffic,
    picture::Picture,
    record::{Record, key},
    words::{percent, rate},
};
use crate::{
    engine::{
        check::now,
        groups::Group,
        origin::Origin,
        processes::{Process, Usage},
    },
    ui::{
        pane::Pane,
        widgets::{column, label, line, paragraph, px, set_class, set_text},
        words::{count, memory, short_span},
    },
};

/// With more width than this, there are two columns.
const BESIDE: f32 = 460.0;

/// A program, or one of its processes.
#[derive(Clone, Copy)]
pub struct Subject<'a> {
    pub group: &'a Group,
    pub process: Option<&'a Process>,
}

impl<'a> Subject<'a> {
    pub fn name(&self) -> &'a str {
        self.process.map_or(&self.group.name, |process| &process.title)
    }

    pub fn usage(&self) -> &'a Usage {
        self.process.map_or(&self.group.usage, |process| &process.usage)
    }
}

/// Names of the rows, and how a number becomes text and a part of the blocks.
type Row = (&'static str, fn(&Usage) -> Option<(String, f64)>);

const ROWS: [Row; 5] = [
    ("cpu", |usage| Some((percent(usage.processor), usage.processor))),
    ("memory", |usage| Some((memory(usage.memory), usage.memory as f64 / (10u64 << 30) as f64))),
    ("gpu", |usage| usage.graphics.map(|part| (percent(part), part))),
    ("vram", |usage| usage.video_memory.map(|bytes| (memory(bytes), bytes as f64 / (10u64 << 30) as f64))),
    ("disk", |usage| traffic(usage).map(|speed| (rate(speed), (speed / 2.6e9).sqrt()))),
];

struct Need {
    row: gtk::Box,
    meter: Rc<Picture<Meter>>,
    text: gtk::Label,
}

pub struct Program {
    pub pane: Pane,
    name: gtk::Label,
    identity: gtk::Label,
    needs: Vec<Need>,
    note: gtk::Label,
    course: Rc<Picture<Columns>>,
    shares: Rc<Picture<Shares>>,
    processes: gtk::Label,
    command: gtk::Label,
    whole: gtk::Box,
}

impl Program {
    pub fn new() -> Self {
        let pane = Pane::new("right now");
        // What is under the mouse stands in the line of the title, as in the panes of the devices.
        let said = label("", &["figure-now"]);
        said.set_ellipsize(pango::EllipsizeMode::Middle);
        said.set_visible(false);
        pane.set_aside(&said);
        let say = move |text: Option<String>| {
            said.set_visible(text.is_some());
            set_text(&said, text.as_deref().unwrap_or_default());
        };
        let (left, right, whole) = (column(12.0), column(14.0), column(14.0));
        let (words, name, identity) = (column(0.0), label("", &["heading"]), label("", &["dim"]));
        words.append(&name);
        words.append(&identity);
        left.append(&words);
        let rows = column(0.0);
        let need = |(name, _): &Row| {
            let row = line(10.0);
            row.add_css_class("captioned");
            let title = label(name, &["quiet"]);
            title.set_width_chars(6);
            let meter = Picture::new(Meter::new(None, 11.0), 12.0, |_| {});
            meter.area.set_valign(Align::Center);
            let text = label("", &["number"]);
            text.set_xalign(1.0);
            text.set_width_chars(9);
            text.set_ellipsize(pango::EllipsizeMode::None);
            row.append(&title);
            row.append(&meter.area);
            row.append(&text);
            rows.append(&row);
            Need { row, meter, text }
        };
        let needs = ROWS.iter().map(need).collect();
        left.append(&rows);
        let note = paragraph("", &["remark"]);
        let course = Picture::new(Columns::new(|palette| palette.primary, false), 64.0, say.clone());
        let shares = Picture::new(Shares::default(), 28.0, say);
        let (processes, command) = (label("", &["quiet"]), paragraph("", &["mono", "quiet"]));
        command.set_wrap_mode(pango::WrapMode::Char);
        command.set_lines(3);
        command.set_ellipsize(pango::EllipsizeMode::End);
        let own = column(4.0);
        own.append(&shares.area);
        own.append(&processes);
        for part in [
            note.upcast_ref::<gtk::Widget>(),
            course.area.upcast_ref(),
            own.upcast_ref(),
            command.upcast_ref(),
        ] {
            right.append(part);
        }
        whole.append(&left);
        whole.append(&right);
        whole.set_margin_top(px(6.0));
        pane.set_content(&whole);
        let (turned, sides) = (whole.clone(), [left, right]);
        course.when_resized(with_width_of(&pane, move |width| {
            let is_wide = width >= px(BESIDE);
            turned.set_orientation(if is_wide {
                gtk::Orientation::Horizontal
            } else {
                gtk::Orientation::Vertical
            });
            turned.set_homogeneous(is_wide);
            turned.set_spacing(px(if is_wide { 32.0 } else { 14.0 }));
            for side in &sides {
                side.set_valign(Align::Start);
            }
        }));
        Self { pane, name, identity, needs, note, course, shares, processes, command, whole }
    }

    /// `is_chosen` says whether somebody wanted to see just this one.
    pub fn show(&self, record: &Record, subject: Option<Subject>, is_chosen: bool) {
        self.pane.set_title(if is_chosen { "selected" } else { "right now" });
        self.whole.set_visible(subject.is_some());
        let Some(subject) = subject else { return };
        let (group, usage) = (subject.group, subject.usage());
        set_text(&self.name, subject.name());
        set_text(&self.identity, &identity(&subject, now()));
        for (need, (_, read)) in self.needs.iter().zip(&ROWS) {
            let value = read(usage);
            let part = value.as_ref().map_or(0.0, |(_, part)| *part);
            if need.meter.set(part, if is_chosen { 1.0 } else { 0.7 }) {
                need.meter.refresh();
            }
            set_class(&need.row, "idle", value.is_none());
            set_text(&need.text, value.as_ref().map_or("–", |(text, _)| text));
        }
        let note = note(subject.process.map_or(&group.origin, |process| &process.origin), version(&subject));
        self.note.set_visible(note.is_some());
        set_text(&self.note, note.as_deref().unwrap_or_default());
        // Only whole programs have a course. Hundreds of single processes come and go all the time.
        let course = record.program(&key(group)).filter(|_| subject.process.is_none());
        self.course.area.set_opacity(if course.is_some() { 1.0 } else { 0.0 });
        if let Some(course) = course {
            let most = course.highest(Columns::fitting(self.course.area.width())).max(0.01);
            self.course.set(course, Scale { top: round_up(most).min(1.0), ..Scale::percent() }, is_chosen);
            self.course.refresh();
        }
        let has_many = subject.process.is_none() && group.processes.len() > 1;
        self.shares.area.set_visible(has_many);
        self.processes.set_visible(has_many);
        if has_many {
            let mut all: Vec<_> =
                group.processes.iter().map(|one| (one.title.to_string(), one.usage.memory)).collect();
            all.sort_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
            self.shares.set(all);
            self.shares.refresh();
            set_text(&self.processes, &format!("{} by memory", count(group.processes.len(), "process")));
        }
        let only = group.processes.first().filter(|_| group.processes.len() == 1);
        let command = subject.process.or(only).map(|process| process.command.trim());
        let command = command.filter(|command| !command.is_empty());
        self.command.set_visible(command.is_some());
        set_text(&self.command, command.unwrap_or_default());
    }
}

/// Passes on how wide the pane is, whenever something inside has got another width.
fn with_width_of(pane: &Pane, resized: impl Fn(i32) + 'static) -> impl Fn(i32) + 'static {
    let pane = pane.downgrade();
    move |_| {
        if let Some(pane) = pane.upgrade() {
            resized(pane.width());
        }
    }
}

fn version<'a>(subject: &Subject<'a>) -> Option<(&'a str, &'a str)> {
    let program = subject.process.map_or(&subject.group.program, |process| &process.program);
    program.version()
}

/// "firefox 151.0.2, for 3 h 21 min"
fn identity(subject: &Subject, now: i64) -> String {
    let (group, process) = (subject.group, subject.process);
    let origin = process.map_or(&group.origin, |process| &process.origin);
    let what = match (process, version(subject)) {
        (Some(process), _) => Some(format!("Process {} of {}", process.id.number, group.name)),
        (_, Some((name, version))) => Some(format!("{name} {version}").trim_end().to_string()),
        _ if group.is_kernel => Some("Part of the kernel".into()),
        _ if *origin == Origin::Outside => Some("Not from a package".into()),
        _ => None,
    };
    let owner = (!group.is_own && !group.is_kernel).then(|| format!("of {}", group.user));
    let started = process.map_or(group.started, |process| process.started);
    let since = (started > 0).then(|| format!("for {}", short_span((now - started).max(0) as u64)));
    [what, owner, since].into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// What an update has to do with it, in words.
fn note(origin: &Origin, version: Option<(&str, &str)>) -> Option<String> {
    match (origin, version) {
        (Origin::Old { now }, Some((_, version))) => {
            Some(format!("Runs {version}. Open it again to get {now}."))
        }
        (Origin::Rebuilt, _) => Some("The system has built it anew. Open it again to get that.".into()),
        (Origin::Elsewhere, _) => Some("Not from the system, but from a shell or your own profile.".into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::engine::program;

    fn group(origin: Origin, package: Option<&str>) -> Group {
        let package = package.map(|name| format!("/nix/store/{}-{name}", "0".repeat(32)));
        let program = program::Program { package, ..program::Program::default() };
        let (name, started) = ("firefox".to_string(), 1000);
        let (user, is_own) = ("demo".into(), true);
        Group { name, program: Arc::new(program), origin, started, user, is_own, ..Group::default() }
    }

    fn says(group: &Group) -> String {
        identity(&Subject { group, process: None }, 1000 + 12_060)
    }

    #[test]
    fn a_program_is_described_in_one_line() {
        let own = group(Origin::Current, Some("firefox-151.0.2"));
        assert_eq!(says(&own), "firefox 151.0.2, for 3 h 21 min");
        assert_eq!(says(&group(Origin::Outside, None)), "Not from a package, for 3 h 21 min");
        let foreign = Group { is_own: false, user: "root".into(), ..group(Origin::Unknown, None) };
        assert_eq!(says(&foreign), "of root, for 3 h 21 min");
        let kernel = Group { is_own: false, is_kernel: true, started: 0, ..group(Origin::Unknown, None) };
        assert_eq!(says(&kernel), "Part of the kernel");
        let process = Process { title: "Web Content".into(), ..Process::default() };
        let subject = Subject { group: &own, process: Some(&process) };
        assert_eq!((subject.name(), identity(&subject, 9)), ("Web Content", "Process 0 of firefox".into()));
    }

    #[test]
    fn an_old_program_says_what_to_do() {
        let old = Origin::Old { now: "152.0".into() };
        let version = Some(("firefox", "151.0.2"));
        assert_eq!(note(&old, version).unwrap(), "Runs 151.0.2. Open it again to get 152.0.");
        assert_eq!(note(&Origin::Current, version), None);
        assert_eq!(note(&Origin::Unknown, None), None);
    }
}
