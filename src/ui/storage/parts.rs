//! The whole store as one bar, and what its parts are. A click on either shows what is in there.

use std::rc::Rc;

use gtk::prelude::*;

use super::{
    super::{
        App,
        pane::Pane,
        widgets::{column, insert, label, line, px, set_text},
        words,
    },
    bar::Bar,
};
use crate::engine::usage::{Part, Usage};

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
    bar: Rc<Bar>,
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
            let (button, size) = entry(part, &bar.samples[part as usize]);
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
        let hint = |part| {
            let (name, sentence) = words(part);
            format!("{name}: {}\n{sentence}", words::size(usage.of(part)))
        };
        self.bar.show(shares(usage), chosen, Part::ALL.map(hint));
    }
}

/// How much of the bar each part takes. What a clean up has brought stays visible as its empty end.
fn shares(usage: &Usage) -> [f64; 5] {
    let whole = usage.before.map_or(usage.total, |before| before.total).max(usage.total).max(1);
    Part::ALL.map(|part| usage.of(part) as f64 / whole as f64)
}

/// One part below the bar: its color, how large it is and what it is.
fn entry(part: Part, sample: &gtk::DrawingArea) -> (gtk::ToggleButton, gtk::Label) {
    let (name, sentence) = words(part);
    let content = line(10.0);
    let button = gtk::ToggleButton::builder().child(&content).tooltip_text(sentence).build();
    let texts = column(0.0);
    let size = label(UNKNOWN, &["version"]);
    texts.append(&size);
    texts.append(&label(name, &["caption"]));
    content.append(sample);
    content.append(&texts);
    button.update_property(&[gtk::accessible::Property::Label(name)]);
    (button, size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::usage::Before;

    #[test]
    fn what_was_cleaned_up_leaves_its_room() {
        let mut usage = Usage { total: 100, system: 60, free: 40, ..Usage::default() };
        assert_eq!(shares(&usage), [0.6, 0.0, 0.0, 0.0, 0.4]);
        (usage.total, usage.free) = (60, 0);
        usage.before = Some(Before { time: 1, total: 100 });
        assert_eq!(shares(&usage), [0.6, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(shares(&Usage::default()), [0.0; 5]);
    }
}
