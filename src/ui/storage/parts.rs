//! The whole store as one bar of blocks, and what its parts are. A click on either shows what is in there.

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

use gtk::{cairo, prelude::*};

use super::super::{
    App,
    drawings::{block, hollow, paint},
    look,
    motion::{self, Spring},
    pane::Pane,
    widgets::{column, insert, label, line, px, pxf, set_text},
    words,
};
use crate::{
    engine::usage::{Part, Usage},
    theme::Palette,
};

/// At 100%: how tall the bar is, how far it is from one block to the next, how much of that is empty, and how much more
/// there is between two parts.
const TALL: f32 = 24.0;
const STEP: f32 = 11.0;
const SPACE: f32 = 3.0;
const GAP: f32 = 8.0;
/// A part of the whole that is too small to be shown.
const NOTHING: f64 = 0.000_01;
/// For a size that nobody knows yet.
const UNKNOWN: &str = "–";

/// The name of a part, and what that means.
pub fn words(part: Part) -> (&'static str, &'static str) {
    match part {
        Part::System => ("Your system", "What runs now, and what the computer starts with."),
        Part::Programs => {
            ("Your programs", "What you have installed for yourself, with earlier versions of it.")
        }
        Part::Other => ("In use elsewhere", "Builds in folders, development shells, and programs that run."),
        Part::Older => ("Older generations", "Only needed to go back to how your system was."),
        Part::Free => {
            ("Not needed", "Old versions and files from builds. Nothing on this computer uses them.")
        }
    }
}

pub struct Parts {
    pub pane: Pane,
    bar: Bar,
    legend: [(Part, gtk::ToggleButton, gtk::Label); 5],
}

impl Parts {
    pub fn new(app: &Rc<App>) -> Self {
        let pane = Pane::new("In the store");
        let bar = Bar::new(app);
        bar.area.set_margin_top(px(4.0));
        bar.area.set_margin_bottom(px(10.0));
        pane.add_row(&bar.area);
        let row = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .column_spacing(px(4.0) as u32)
            .homogeneous(true)
            .min_children_per_line(2)
            .max_children_per_line(5)
            .css_classes(["parts"])
            .build();
        let mut first: Option<gtk::ToggleButton> = None;
        let legend = Part::ALL.map(|part| {
            let (button, size) = entry(part);
            button.set_group(first.as_ref());
            first.get_or_insert_with(|| button.clone());
            let choosing = Rc::clone(app);
            // Not `toggled`, which the program itself causes as well.
            button.connect_clicked(move |_| choosing.choose_part(part));
            insert(&row, &button);
            (part, button, size)
        });
        pane.add_row(&row);
        Self { pane, bar, legend }
    }

    pub fn update(&self, app: &App) {
        let (data, chosen) = (app.data.borrow(), app.choices.borrow().part);
        let usage = &data.usage;
        for (part, button, size) in &self.legend {
            let known = (usage.total > 0).then(|| words::size(usage.of(*part)));
            set_text(size, known.as_deref().unwrap_or(UNKNOWN));
            button.set_active(*part == chosen);
        }
        self.bar.show(usage, chosen);
    }
}

/// One part below the bar: its color, how large it is and what it is.
fn entry(part: Part) -> (gtk::ToggleButton, gtk::Label) {
    let (name, sentence) = words(part);
    let content = line(10.0);
    let button = gtk::ToggleButton::builder().child(&content).tooltip_text(sentence).build();
    let sample = gtk::DrawingArea::builder()
        .content_width(px(STEP * 2.0))
        .content_height(px(TALL))
        .valign(gtk::Align::Center)
        .build();
    let owner = button.downgrade();
    sample.set_draw_func(move |_, context, _, height| {
        let is_chosen = owner.upgrade().is_some_and(|owner| owner.is_active());
        for at in [0.0, STEP] {
            draw(context, &look().palette, (part, is_chosen), f64::from(pxf(at)).round(), height.into());
        }
    });
    let redrawn = sample.clone();
    button.connect_toggled(move |_| redrawn.queue_draw());
    let texts = column(0.0);
    let size = label(UNKNOWN, &["version"]);
    texts.append(&size);
    texts.append(&label(name, &["caption"]));
    content.append(&sample);
    content.append(&texts);
    button.update_property(&[gtk::accessible::Property::Label(name)]);
    (button, size)
}

/// Draws a block of a part at this place. The chosen part is bright, and what can go has nothing inside.
fn draw(context: &cairo::Context, palette: &Palette, (part, is_chosen): (Part, bool), x: f64, height: f64) {
    let place = (x, 0.0, f64::from(pxf(STEP - SPACE)).round(), height);
    let light: f32 = if is_chosen { 1.0 } else { 0.38 };
    match part {
        Part::Free => {
            // A thin line needs more light than an area.
            paint(context, palette.surface_highest.mix(palette.primary, light.max(0.6)), 1.0);
            hollow(context, place);
        }
        _ => {
            paint(context, palette.surface_highest.mix(palette.primary, light), 1.0);
            block(context, place);
        }
    }
}

/// How many blocks each part gets. What is there has at least one, and together they are as many as their sizes say.
/// The sizes are parts of 1.
fn blocks(sizes: &[f64; 5], count: usize) -> [usize; 5] {
    let is_there = |size: f64| size > NOTHING;
    let (mut end, mut given) = (0.0, 0);
    std::array::from_fn(|at| {
        end += sizes[at];
        if !is_there(sizes[at]) {
            return 0;
        }
        let later = sizes[at + 1..].iter().filter(|size| is_there(**size)).count();
        let wanted = ((end * count as f64).round() as usize).saturating_sub(given).max(1);
        let own = wanted.min(count.saturating_sub(given + later));
        given += own;
        own
    })
}

/// Where the blocks of each part begin and end in a bar of this width, with those that nothing is in at the end.
struct Layout {
    parts: [Range<f64>; 5],
    empty: Range<f64>,
    step: f64,
}

impl Layout {
    fn new(sizes: &[f64; 5], width: f64) -> Self {
        let (step, space, gap) = (f64::from(pxf(STEP)), f64::from(pxf(SPACE)), f64::from(pxf(GAP)));
        let used: f64 = sizes.iter().sum();
        // What can go turns into what is empty, so there is no gap between these two. Then nothing moves when it goes.
        let [others @ .., free] = sizes;
        let groups = others.iter().chain([&(free + 1.0 - used)]).filter(|size| **size > NOTHING).count();
        let room = width + space - gap * groups.saturating_sub(1) as f64;
        let count = (room / step).floor().max(1.0) as usize;
        let step = room / count as f64;
        let own = blocks(sizes, count);
        let mut at = 0.0;
        let parts = std::array::from_fn(|part| {
            let start = at;
            at += own[part] as f64 * step;
            let end = at;
            if own[part] > 0 && part < others.len() {
                at += gap;
            }
            start..end
        });
        let rest = count - own.iter().sum::<usize>();
        Self { parts, empty: at..at + rest as f64 * step, step }
    }

    fn at(&self, x: f64) -> Option<Part> {
        Part::ALL.into_iter().zip(&self.parts).find(|(_, place)| place.contains(&x)).map(|(part, _)| part)
    }

    fn blocks(&self, place: &Range<f64>) -> impl Iterator<Item = f64> + use<> {
        let (start, step) = (place.start, self.step);
        let count = ((place.end - place.start) / step).round() as usize;
        (0..count).map(move |block| (start + block as f64 * step).round())
    }
}

struct Shown {
    /// How large the parts are right now, as parts of the whole bar, and how large they will be.
    sizes: [Spring; 5],
    goal: Cell<[f64; 5]>,
    moves: Cell<bool>,
    chosen: Cell<Part>,
    /// The words for each part, for whoever points at it.
    hints: RefCell<[String; 5]>,
}

impl Shown {
    fn layout(&self, width: i32) -> Layout {
        Layout::new(&self.sizes.each_ref().map(Spring::at), width.into())
    }
}

struct Bar {
    area: gtk::DrawingArea,
    shown: Rc<Shown>,
}

impl Bar {
    fn new(app: &Rc<App>) -> Self {
        let area =
            gtk::DrawingArea::builder().hexpand(true).content_height(px(TALL)).has_tooltip(true).build();
        // The buttons below it say the same, and the keyboard reaches them.
        area.set_accessible_role(gtk::AccessibleRole::Presentation);
        let shown = Rc::new(Shown {
            sizes: Default::default(),
            goal: Cell::default(),
            moves: Cell::default(),
            chosen: Cell::default(),
            hints: RefCell::default(),
        });
        let drawn = Rc::clone(&shown);
        area.set_draw_func(move |_, context, width, height| {
            let (look, layout, height) = (look(), drawn.layout(width), f64::from(height));
            for (part, place) in Part::ALL.into_iter().zip(&layout.parts) {
                let part = (part, part == drawn.chosen.get());
                layout.blocks(place).for_each(|x| draw(context, &look.palette, part, x, height));
            }
            paint(context, look.palette.surface.mix(look.palette.surface_highest, 0.6), 1.0);
            let wide = f64::from(pxf(STEP - SPACE)).round();
            layout.blocks(&layout.empty).for_each(|x| block(context, (x, 0.0, wide, height)));
        });
        let pointed = Rc::clone(&shown);
        area.connect_query_tooltip(move |area, x, _, _, tooltip| {
            let part = pointed.layout(area.width()).at(x.into());
            let hint = part.and_then(|part| Part::ALL.iter().position(|other| *other == part));
            tooltip.set_text(hint.map(|at| pointed.hints.borrow()[at].clone()).as_deref());
            hint.is_some()
        });
        let (click, clicked, app) = (gtk::GestureClick::new(), Rc::clone(&shown), Rc::clone(app));
        click.connect_released(move |click, _, x, _| {
            let width = click.widget().map_or(0, |area| area.width());
            if let Some(part) = clicked.layout(width).at(x) {
                app.choose_part(part);
            }
        });
        area.add_controller(click);
        Self { area, shown }
    }

    fn show(&self, usage: &Usage, chosen: Part) {
        let shown = &self.shown;
        if shown.chosen.replace(chosen) != chosen {
            self.area.queue_draw();
        }
        let hint = |part| {
            let (name, sentence) = words(part);
            format!("{name}: {}\n{sentence}", words::size(usage.of(part)))
        };
        shown.hints.replace(Part::ALL.map(hint));
        // What a clean up has brought stays visible as the empty end of the bar.
        let whole = usage.before.map_or(usage.total, |before| before.total).max(usage.total).max(1);
        let goal = Part::ALL.map(|part| usage.of(part) as f64 / whole as f64);
        let before = shown.goal.replace(goal);
        if before == goal {
            return;
        }
        let is_first = before.iter().all(|size| *size == 0.0);
        if is_first || !look().animations {
            shown.sizes.iter().zip(goal).for_each(|(size, goal)| size.jump(goal));
            self.area.queue_draw();
        } else if !shown.moves.replace(true) {
            let shown = Rc::clone(shown);
            motion::run(&self.area, move |area, seconds| {
                let goal = shown.goal.get();
                // All of them, not only until the first one that still moves.
                let moves =
                    shown.sizes.iter().zip(goal).filter(|(size, goal)| size.step(*goal, seconds, 60.0, 0.0));
                shown.moves.set(moves.count() > 0);
                area.queue_draw();
                shown.moves.get()
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_parts_have_a_block_as_well() {
        assert_eq!(blocks(&[0.5, 0.0, 0.25, 0.01, 0.24], 100), [50, 0, 25, 1, 24]);
        assert_eq!(blocks(&[0.98, 0.000_001, 0.003, 0.004, 0.012_999], 100), [97, 0, 1, 1, 1]);
        assert_eq!(blocks(&[0.999, 0.0, 0.0, 0.0, 0.001], 100), [99, 0, 0, 0, 1]);
        // After a clean up, the bar has an empty end.
        assert_eq!(blocks(&[0.5, 0.0, 0.25, 0.0, 0.0], 100), [50, 0, 25, 0, 0]);
        assert_eq!(blocks(&[0.0; 5], 100), [0; 5]);
        assert_eq!(blocks(&[0.2; 5], 3).iter().sum::<usize>(), 3);
    }

    #[test]
    fn a_part_is_found_where_it_is_drawn() {
        let sizes = [0.4, 0.0, 0.3, 0.0, 0.3];
        let layout = Layout::new(&sizes, 1000.0);
        for (part, place) in Part::ALL.into_iter().zip(&layout.parts).filter(|(_, place)| !place.is_empty()) {
            assert_eq!(layout.at((place.start + place.end) / 2.0), Some(part));
            assert_eq!(layout.at(place.end + 1.0), None);
        }
        // The last block ends where the bar ends.
        assert!((layout.parts[4].end - 1000.0 - f64::from(SPACE)).abs() < 0.01);
        assert_eq!(layout.at(-1.0), None);
        // What was cleaned up leaves its room, and the parts before it stay where they are.
        let after = Layout::new(&[0.4, 0.0, 0.3, 0.0, 0.0], 1000.0);
        assert_eq!(after.parts[..3], layout.parts[..3]);
        assert_eq!(after.empty, layout.parts[4]);
    }
}
