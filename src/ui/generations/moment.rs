//! One generation: its piece of the line, and beside it a row that opens in its place.

use std::rc::Rc;

use gtk::{Align, prelude::*};

use super::{
    super::{
        App, diff, drawings, look,
        page::{Page, What},
        rail::{Line, Paint, Shape, rail},
        widgets::{Slot, badge, column, describe, icon, label, line, paragraph, px, set_class, waiting},
    },
    compare::Difference,
    facts::{Changed, Dot, Form, Known, Piece, Row, Thread},
};
use crate::theme::Color;

/// How far below the upper end of a line its dot is, which is the middle of its first line of text.
const MIDDLE: f32 = 23.0;
/// The same where everything stands in three lines.
const NARROW_MIDDLE: f32 = 33.0;
/// The box to mark a generation, or the sign that it stays.
const MARK: f32 = 18.0;
/// How long a row takes to open, in milliseconds.
const OPENING: u32 = 160;

/// What an open row shows below itself.
#[derive(Clone, PartialEq)]
struct Details {
    /// The number of the generation before, and whether it is the same system.
    before: Option<(u32, bool)>,
    difference: Option<Difference>,
    form: Form,
    /// It is written into the text.
    accent: Color,
}

pub struct Moment {
    pub whole: gtk::Box,
    piece: Slot<Piece>,
    line: gtk::Box,
    lock: gtk::DrawingArea,
    check: gtk::CheckButton,
    open: gtk::Button,
    inside: gtk::Box,
    row: Slot<Row>,
    chevron: gtk::DrawingArea,
    pub revealer: gtk::Revealer,
    details: Slot<Option<Details>>,
}

impl Moment {
    pub fn new(app: &Rc<App>, number: u32) -> Self {
        let whole = line(4.0);
        whole.add_css_class("moment");
        whole.set_widget_name(&format!("generation {number}"));
        // Its piece of the line is as tall as the row, but the row is not taller than it has to be.
        whole.set_vexpand(false);

        let lock = icon("lock");
        lock.set_opacity(0.4);
        lock.set_size_request(px(MARK), -1);
        describe(&lock, "In use, so it stays");
        let check = gtk::CheckButton::builder()
            .css_classes(["mark"])
            .valign(Align::Center)
            .width_request(px(MARK))
            .build();
        describe(&check, &format!("Mark generation {number}"));
        let marking = Rc::clone(app);
        check.connect_toggled(move |check| {
            let is_new = {
                let marked = &mut marking.choices.borrow_mut().marked;
                if check.is_active() { marked.insert(number) } else { marked.remove(&number) }
            };
            if is_new {
                marking.changed_on(&[Page::Generations], What::CHOICE);
            }
        });

        let (inside, row, chevron) = (line(14.0), Slot::new(), icon("next"));
        row.place.set_hexpand(true);
        chevron.add_css_class("chevron");
        inside.append(&row.place);
        inside.append(&chevron);
        let open = gtk::Button::builder().child(&inside).css_classes(["open"]).hexpand(true).build();
        open.update_property(&[gtk::accessible::Property::Label(&format!("Generation {number}"))]);
        let opening = Rc::clone(app);
        open.connect_clicked(move |_| {
            let is_open = opening.choices.borrow().opened == Some(number);
            opening.choices.borrow_mut().opened = (!is_open).then_some(number);
            opening.changed_on(&[Page::Generations], What::CHOICE);
        });

        let (piece, line_, beside, details) = (Slot::new(), line(8.0), column(0.0), Slot::new());
        line_.append(&lock);
        line_.append(&check);
        line_.append(&open);
        details.place.add_css_class("inside");
        let revealer = gtk::Revealer::builder()
            .child(&details.place)
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .build();
        beside.append(&line_);
        beside.append(&revealer);
        whole.append(&piece.place);
        whole.append(&beside);
        Self { whole, piece, line: line_, lock, check, open, inside, row, chevron, revealer, details }
    }

    /// Puts the row below another one, or at the top. Nothing happens if it is there already.
    pub fn put(&self, place: &gtk::Box, above: Option<&Self>) {
        let above = above.map(|above| above.whole.upcast_ref::<gtk::Widget>());
        if self.whole.parent().is_none() {
            place.insert_child_after(&self.whole, above);
        } else if self.whole.prev_sibling().as_ref() != above {
            place.reorder_child_after(&self.whole, above);
        }
    }

    pub fn update(&self, known: &Known, at: usize, form: Form) {
        let one = &known.list[at];
        set_class(&self.whole, "leaving", known.leaving.contains(&one.number));
        self.piece.show(known.piece(at, form), |place, piece| place.append(&draw(piece)));
        self.line.set_height_request(px(middle(form) * 2.0));
        self.lock.set_visible(one.is_protected());
        self.check.set_visible(!one.is_protected());
        self.check.set_active(known.marked.contains(&one.number));
        self.inside.set_spacing(px(spacing(form)));
        self.row.show(known.row(at, form), |place, row| place.append(&write(row)));
    }

    /// Opens the row or closes it. It glides, unless something else has to move at the same time.
    pub fn open(&self, app: &Rc<App>, known: &Known, at: usize, form: Form, glides: bool) {
        let before = known.before(at).map(|before| (before.number, before.path == known.list[at].path));
        let difference = known.differences.get(&known.list[at].number).cloned();
        let shown = Details { before, difference, form, accent: look().palette.primary };
        self.details.show(Some(shown), |place, shown| {
            if let Some(shown) = shown {
                details(app, place, shown);
            }
        });
        self.reveal(true, glides);
    }

    pub fn close(&self, glides: bool) {
        let focus = self.whole.root().and_then(|root| root.focus());
        if self.revealer.reveals_child() && focus.is_some_and(|focus| focus.is_ancestor(&self.revealer)) {
            self.open.grab_focus();
        }
        self.reveal(false, glides);
        if !self.revealer.is_child_revealed() {
            self.details.show(None, |_, _| {});
        }
    }

    fn reveal(&self, is_open: bool, glides: bool) {
        self.revealer.set_transition_duration(if glides && look().animations { OPENING } else { 0 });
        self.revealer.set_reveal_child(is_open);
        set_class(&self.whole, "opened", is_open);
        set_class(&self.chevron, "down", is_open);
        self.open.update_state(&[gtk::accessible::State::Expanded(Some(is_open))]);
    }
}

fn middle(form: Form) -> f32 {
    if form == Form::Narrow { NARROW_MIDDLE } else { MIDDLE }
}

fn spacing(form: Form) -> f32 {
    if form == Form::Narrow { 8.0 } else { 14.0 }
}

fn draw(piece: &Piece) -> gtk::DrawingArea {
    let line = |thread: Option<Thread>| match thread {
        None => Line::Nothing,
        Some(Thread::Coming) => Line::Broken(|palette| palette.tertiary),
        Some(Thread::Loose) => Line::Broken(|palette| palette.outline),
        Some(Thread::Firm) => Line::Through(|palette| palette.outline.mix(palette.primary, 0.35)),
    };
    let dot: (Shape, Paint) = match piece.dot {
        Dot::Running => (Shape::Glowing, |palette| palette.primary),
        Dot::Next => (Shape::Ring, |palette| palette.tertiary),
        Dot::Marked => (Shape::Ring, |palette| palette.error),
        Dot::Leaving => (Shape::Ring, |palette| palette.on_surface_variant),
        Dot::Booted => (Shape::Full, |palette| palette.secondary),
        Dot::Kept => (Shape::Full, |palette| palette.on_surface_variant),
    };
    let width = if piece.form == Form::Narrow { 22.0 } else { 32.0 };
    let drawing = rail(width, middle(piece.form), dot, line(piece.above), line(piece.below));
    drawing.set_vexpand(true);
    drawing
}

/// Everything in one line, or in several where there is less room.
fn write(row: &Row) -> gtk::Box {
    let inside = line(spacing(row.form));
    inside.set_vexpand(true);
    let figure = label(&row.number.to_string(), &["figure"]);
    figure.set_width_chars(row.digits as i32);
    inside.append(&figure);

    let badges = line(6.0);
    for (text, class) in &row.badges {
        badges.append(&badge(text, class));
    }
    let date = label(&row.date, &["version"]);
    date.set_tooltip_text(Some(&row.ago));
    let system = label(&row.system, &["caption"]);
    let changed = changed(row);
    let own_size = row.own_size.as_ref().map(|size| {
        let size = label(size, &["mono", "quiet"]);
        size.set_xalign(1.0);
        size.set_tooltip_text(Some("Only this generation needs that much"));
        size
    });
    if row.form == Form::Wide {
        date.set_width_chars(18);
        badges.set_size_request(px(170.0), -1);
        system.set_width_chars(26);
        inside.append(&date);
        inside.append(&badges);
        inside.append(&system);
        inside.append(&amount(row));
        inside.append(&changed);
        if let Some(size) = own_size {
            size.set_width_chars(9);
            inside.append(&size);
        }
        return inside;
    }
    let (words, first) = (column(2.0), line(8.0));
    words.set_valign(Align::Center);
    first.append(&date);
    first.append(&badges);
    words.append(&first);
    words.append(&system);
    inside.append(&words);
    if row.form == Form::Narrow {
        words.set_hexpand(true);
        words.set_margin_top(px(6.0));
        words.set_margin_bottom(px(6.0));
        changed.set_halign(Align::Start);
        words.append(&changed);
    } else {
        words.set_size_request(px(230.0), -1);
        let last = column(2.0);
        last.set_valign(Align::Center);
        changed.set_halign(Align::End);
        last.append(&changed);
        if let Some(size) = own_size {
            last.append(&size);
        }
        inside.append(&amount(row));
        inside.append(&last);
    }
    inside
}

/// "+2 −4 ~31", or why there is no such thing.
fn changed(row: &Row) -> gtk::Widget {
    match &row.changed {
        Changed::Counts(counts) => diff::counts(*counts, row.form != Form::Narrow).upcast(),
        Changed::Words(short, long) => {
            let words = label(short, &["caption"]);
            words.set_tooltip_text(Some(long));
            words.upcast()
        }
    }
}

/// How much changed compared to the other generations, as blocks in the colors of what it was.
fn amount(row: &Row) -> gtk::DrawingArea {
    let counts = if let Changed::Counts(counts) = row.changed { counts } else { [0; 3] };
    drawings::amounts(counts, row.most)
}

fn details(app: &Rc<App>, place: &gtk::Box, shown: &Details) {
    let say = |text: &str| place.append(&paragraph(text, &["dim"]));
    let Some((before, is_same)) = shown.before else {
        return say("This is the oldest one that is left, so there is nothing to compare it with.");
    };
    match &shown.difference {
        None => {
            let waiting = waiting(&format!("Comparing it with {before}"));
            waiting.set_halign(Align::Start);
            place.append(&waiting);
        }
        Some(Difference::Gone(text)) => say(&format!("It cannot be compared with {before}: {text}")),
        Some(Difference::Known(_)) if is_same => say(&format!("The same system as {before}")),
        Some(Difference::Known(changes)) => {
            let title = format!("Compared with {before}");
            diff::part(app, place, &title, changes, if shown.form == Form::Wide { 2 } else { 1 });
        }
    }
}
