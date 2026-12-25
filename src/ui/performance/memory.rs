//! The pane of the memory of the computer. It has no colors for how full it is: what is in use does its work, and what
//! is only a copy of a file makes room when somebody needs it.

use std::rc::Rc;

use gtk::prelude::*;

use super::{
    blocks::{Cells, Full},
    columns::{Columns, Scale},
    device::{Captions, Device, Figure},
    graphics::memory_box,
    picture::Picture,
    record::Record,
    words::{degrees, percent, waiting, whole_bytes},
};
use crate::{
    engine::{memory::Modules, performance::Moment},
    ui::{
        widgets::{paragraph, set_text},
        words::memory_of,
    },
};

pub struct Memory {
    pub device: Rc<Device>,
    cells: Rc<Picture<Cells>>,
    course: Rc<Picture<Columns>>,
    more: Captions,
    about: gtk::Label,
}

impl Memory {
    pub fn new(turn: impl Fn() + Clone + 'static) -> Self {
        let device = Device::new("ram", "the memory", turn);
        let cells = device.picture(Cells::default(), 12.0);
        let course = device.picture(Columns::new(|palette| palette.primary, true), 60.0);
        let (more, about) = (Captions::new(), paragraph("", &["quiet"]));
        device.pane.add_row(&memory_box(&device, &course, &cells, &about, &[more.widget.upcast_ref()]));
        device.follow(&cells, |_| {});
        Self { device, cells, course, more, about }
    }

    /// `own` is the program that the page is about, and `is_chosen` whether somebody has chosen it.
    pub fn show(&self, record: &Record, own: Option<(String, u64)>, is_chosen: bool, is_bright: bool) {
        let Some(moment) = &record.moment else { return };
        let memory = moment.memory;
        let all = memory.all.max(1);
        self.device.set(Figure {
            now: memory_of(memory.used, memory.all),
            short: percent(memory.used as f64 / all as f64),
            ..Figure::default()
        });
        self.cells.set(Full { all, used: memory.used, cache: memory.cache, own, is_chosen });
        self.cells.refresh();
        if self.device.is_large() {
            self.course.set(
                &record.memory,
                Scale { top: all as f64, words: whole_bytes, hot: None },
                is_bright,
            );
            self.course.refresh();
            self.more.set(&facts(moment));
            set_text(&self.about, &sentence(&moment.about.modules, &moment.module_heat));
        }
    }
}

fn facts(moment: &Moment) -> Vec<(String, String, bool)> {
    let (moved, room) = moment.memory.swap;
    let name = if moment.about.is_packed { "packed to save room" } else { "moved to a disk" };
    let swap = (room > 0).then(|| (name.to_string(), memory_of(moved, room), false));
    swap.into_iter().chain(waiting(moment.pressure.memory)).collect()
}

/// "2 × 16 GiB DDR5 at 6000 MT/s by G.Skill, 2 of 4 places, 50 °C"
fn sentence(modules: &Modules, heat: &[Option<f64>]) -> String {
    let mut kinds: Vec<(String, usize)> = Vec::new();
    for module in &modules.list {
        let speed = module.speed.map(|speed| format!(" at {speed} MT/s")).unwrap_or_default();
        let maker = Some(&module.maker).filter(|maker| !maker.is_empty());
        let maker = maker.map(|maker| format!(" by {maker}")).unwrap_or_default();
        let kind = format!("{} {}{speed}{maker}", whole_bytes(module.size as f64), module.kind);
        match kinds.iter_mut().find(|(known, _)| *known == kind) {
            Some((_, count)) => *count += 1,
            None => kinds.push((kind, 1)),
        }
    }
    let kinds = kinds.into_iter().map(|(kind, count)| format!("{count} × {kind}"));
    let (used, all) = (modules.list.len(), modules.places);
    let places = (used > 0 && all > used).then(|| format!("{used} of {all} places"));
    let warmest = heat.iter().flatten().copied().reduce(f64::max).map(degrees);
    kinds.chain(places).chain(warmest).collect::<Vec<_>>().join(", ")
}
