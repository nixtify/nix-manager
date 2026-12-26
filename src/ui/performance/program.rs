//! The program that the page is about: the one that works most right now, or the one that somebody has chosen. What it
//! is, since when it runs, and what it needs.

use std::rc::Rc;

use gtk::{Align, pango, prelude::*};

use super::{
    blocks::{Meter, Shares},
    columns::{Columns, Scale, round_up, span},
    device::Caption,
    order::{Sort, need},
    picture::Picture,
    record::{Record, key},
    words::{NONE, percent},
};
use crate::{
    engine::{
        check::now,
        groups::Group,
        origin::Origin,
        processes::{Process, Usage},
    },
    ui::{
        mosaic::Rows,
        pane::Pane,
        widgets::{column, label, line, paragraph, px, remark, set_class, set_text},
        words::{count, short_span},
    },
};

/// With more width than this, there are two columns.
const BESIDE: f32 = 460.0;
/// From one thing about the program to the next one.
const BETWEEN: f32 = 14.0;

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

    pub fn processes(&self) -> &'a [Process] {
        self.process.map_or(&self.group.processes, std::slice::from_ref)
    }

    pub fn is_halted(&self) -> bool {
        self.process.map_or_else(|| self.group.is_halted(), |process| process.is_halted)
    }

    pub fn usage(&self) -> &'a Usage {
        self.process.map_or(&self.group.usage, |process| &process.usage)
    }
}

const ROWS: [(&str, Sort); 5] = [
    ("cpu", Sort::Processor),
    ("memory", Sort::Memory),
    ("gpu", Sort::Graphics),
    ("vram", Sort::Video),
    ("disk", Sort::Disk),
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
    since: gtk::Label,
    needs: Vec<Need>,
    note: gtk::Label,
    remark: gtk::Box,
    /// How busy the processor was with it.
    course: Rc<Picture<Columns>>,
    now: Caption,
    past: gtk::Box,
    shares: Rc<Picture<Shares>>,
    processes: gtk::Label,
    command: gtk::Label,
    whole: gtk::Box,
}

impl Program {
    pub fn new() -> Self {
        let pane = Pane::new("Right now");
        // What is under the mouse stands in the line of the title, as in the panes of the devices.
        let said = label("", &["figure-now"]);
        said.set_ellipsize(pango::EllipsizeMode::Middle);
        said.set_visible(false);
        pane.set_aside(&said);
        let say = move |text: Option<String>| {
            said.set_visible(text.is_some());
            set_text(&said, text.as_deref().unwrap_or_default());
        };
        // What there is no room for is left out, the most important comes first.
        let (left, right, whole) = (column(12.0), Rows::new(0, px(BETWEEN)), column(BETWEEN));
        let (words, name) = (column(0.0), label("", &["heading"]));
        let [identity, since] = [0; 2].map(|_| label("", &["dim"]));
        words.append(&name);
        words.append(&identity);
        words.append(&since);
        left.append(&words);
        let rows = column(0.0);
        let need = |(name, _): &(&str, Sort)| {
            let row = line(10.0);
            row.add_css_class("captioned");
            let title = label(name, &["quiet"]);
            title.set_width_chars(6);
            let meter = Picture::new(Meter::new(None), 12.0, |_| {});
            meter.area.set_valign(Align::Center);
            let text = label("", &["number"]);
            text.set_xalign(1.0);
            text.set_width_chars(8);
            text.set_ellipsize(pango::EllipsizeMode::None);
            row.append(&title);
            row.append(&meter.area);
            row.append(&text);
            rows.append(&row);
            Need { row, meter, text }
        };
        let needs: Vec<Need> = ROWS.iter().map(need).collect();
        left.append(&rows);
        let note = paragraph("", &[]);
        let remark = remark(&note, false);
        let course = Picture::new(Columns::new(|palette| palette.primary, false), 64.0, say.clone());
        let (now, past) = (Caption::new(""), column(4.0));
        past.append(&now.widget);
        past.append(&course.area);
        let shares = Picture::new(Shares::default(), 28.0, say);
        let (processes, command) = (label("", &["quiet"]), paragraph("", &["mono", "quiet"]));
        command.set_wrap_mode(pango::WrapMode::Char);
        command.set_lines(3);
        command.set_ellipsize(pango::EllipsizeMode::End);
        let own = column(4.0);
        own.append(&shares.area);
        own.append(&processes);
        for part in
            [remark.upcast_ref::<gtk::Widget>(), past.upcast_ref(), own.upcast_ref(), command.upcast_ref()]
        {
            right.add(part);
        }
        right.set_vexpand(true);
        whole.append(&left);
        whole.append(&right);
        whole.set_margin_top(px(6.0));
        whole.set_margin_bottom(px(8.0));
        pane.add_row(&whole);
        let turned = whole.clone();
        // These blocks are always there, whatever else there is no room for.
        needs[0].meter.when_resized(with_width_of(&pane, move |width| {
            let is_wide = width >= px(BESIDE);
            turned.set_orientation(if is_wide {
                gtk::Orientation::Horizontal
            } else {
                gtk::Orientation::Vertical
            });
            turned.set_homogeneous(is_wide);
            turned.set_spacing(px(if is_wide { 32.0 } else { BETWEEN }));
        }));
        Self {
            pane,
            name,
            identity,
            since,
            needs,
            note,
            remark,
            course,
            now,
            past,
            shares,
            processes,
            command,
            whole,
        }
    }

    /// `is_chosen` says whether somebody wanted to see just this one.
    pub fn show(&self, record: &Record, subject: Option<Subject>, is_chosen: bool) {
        self.pane.set_title(if is_chosen { "Selected" } else { "Right now" });
        self.whole.set_visible(subject.is_some());
        let Some(subject) = subject else { return };
        let (group, usage) = (subject.group, subject.usage());
        set_text(&self.name, subject.name());
        set_text(&self.identity, &identity(&subject));
        set_text(&self.since, &since(&subject, now()));
        let has_graphics = record.moment.as_ref().is_some_and(|moment| !moment.about.cards.is_empty());
        for (row, (_, of)) in self.needs.iter().zip(&ROWS) {
            row.row.set_visible(has_graphics || !matches!(of, Sort::Graphics | Sort::Video));
            let value = need(usage, *of);
            set_class(&row.row, "idle", value.is_none());
            let (text, part) = value.unwrap_or_else(|| (NONE.into(), 0.0));
            if row.meter.set(part, if is_chosen { 1.0 } else { 0.7 }) {
                row.meter.refresh();
            }
            set_text(&row.text, &text);
        }
        let note = note(subject.process.map_or(&group.origin, |process| &process.origin), version(&subject));
        self.remark.set_visible(note.is_some());
        set_text(&self.note, note.as_deref().unwrap_or_default());
        // Only whole programs have a course. Hundreds of single processes come and go all the time.
        let course = record.program(&key(group)).filter(|_| subject.process.is_none());
        self.past.set_visible(course.is_some());
        if let Some(course) = course {
            let top = round_up(course.highest().max(0.01)).min(1.0);
            self.now.set(&format!("cpu, {}", span()), &course.now().map_or("…".into(), percent), false);
            self.course.set(course, Scale { top, ..Scale::percent() });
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

/// "firefox 151.0.2", and whose it is if it belongs to somebody else.
fn identity(subject: &Subject) -> String {
    let (group, process) = (subject.group, subject.process);
    let origin = process.map_or(&group.origin, |process| &process.origin);
    let what = match (process, version(subject)) {
        (Some(process), _) => format!("Process {} of {}", process.id.number, group.name),
        (_, Some((name, version))) => format!("{name} {version}").trim_end().to_string(),
        _ if group.is_kernel => return "Part of the kernel".into(),
        _ if *origin == Origin::Outside => "Not from a package".into(),
        _ => "Not known where it is from".into(),
    };
    if group.is_own { what } else { format!("{what}, of {}", group.user) }
}

/// "Running for 3 h 21 min"
fn since(subject: &Subject, now: i64) -> String {
    match subject.process.map_or(subject.group.started, |process| process.started) {
        ..=0 => "Running since the start".into(),
        started => format!("Running for {}", short_span((now - started).max(0) as u64)),
    }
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

    #[test]
    fn a_program_says_what_it_is() {
        let says = |group: &Group| identity(&Subject { group, process: None });
        let own = group(Origin::Current, Some("firefox-151.0.2"));
        assert_eq!(says(&own), "firefox 151.0.2");
        assert_eq!(says(&group(Origin::Outside, None)), "Not from a package");
        let foreign = Group { is_own: false, user: "root".into(), ..own.clone() };
        assert_eq!(says(&foreign), "firefox 151.0.2, of root");
        let kernel = Group { is_kernel: true, started: 0, ..group(Origin::Unknown, None) };
        assert_eq!(says(&kernel), "Part of the kernel");
        let process = Process { title: "Web Content".into(), ..Process::default() };
        let subject = Subject { group: &own, process: Some(&process) };
        assert_eq!((subject.name(), identity(&subject)), ("Web Content", "Process 0 of firefox".into()));
        let whole = |group| since(&Subject { group, process: None }, 1000 + 12_060);
        assert_eq!(
            (whole(&own), whole(&kernel)),
            ("Running for 3 h 21 min".into(), "Running since the start".into())
        );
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
